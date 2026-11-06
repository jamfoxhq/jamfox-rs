//! The seven `jamfox:v0` imports, the `jamfox:test` ones `jamfox exec` adds for tests, and WASI's
//! `random_get`, each wrapped in a safe function. Nothing else in the SDK names an import.
//!
//! With `region`, which owns the buffers the runtime writes and reads, and `frame`, which owns the
//! frames' layouts, this module is the whole ABI. Replacing the ABI, with wasip2 or wasip3 for
//! example, rewrites those three modules and no game. The runtime keeps its side of the same
//! contract, `jamfox:v0`, in its own code.
//!
//! The store's wrappers take and return owned bytes, and size their scratch buffers from what the
//! runtime answers, so the rest of the SDK never sees a capacity or a sign convention. The layouts
//! the store answers in (a page of rows, a timer's instant) are the ABI too, so they are read here.
//!
//! On every target but `wasm32-wasi*` there is no runtime to call, and each wrapper panics, naming
//! the import it would have called. So a game's native tests, and the SDK's, run everything but
//! these.

use crate::region::Region;

/// The collection the runtime serves the timers from: a row's key is a timer's name, and its value
/// the instant the game set the timer for, as 8 bytes of little-endian nanoseconds since the Unix
/// epoch. The runtime faults on every write to a collection whose name begins `jamfox:`, so this is
/// read-only; the outbox is how a timer changes.
const TIMERS: &str = "jamfox:timers";

/// How much `get` reads a value into before it knows the value's length: room for the largest value
/// the runtime stores today, 4 KiB, so that a read takes one call. The runtime's limit is not the
/// SDK's to know, so a value past this, from a runtime that has raised it, costs a second call.
const GET_FIRST: usize = 4 * 1024;

/// The first page a walk of the store reads, room for several of the largest rows the runtime
/// stores today. A row bigger than the page, from a runtime that has raised its limits, costs one
/// more call, with a page that holds it, and the walk keeps the bigger page from then on.
const PAGE_FIRST: usize = 16 * 1024;

/// Hands the runtime the inbox and the outbox, replacing any it held, and answers how many frames
/// it wrote into the inbox: 1 when a frame was waiting and fits, 0 when nothing was waiting, or −N
/// when the waiting frame needs an inbox of at least N bytes, in which case nothing was written
/// and the frame waits for an attach whose inbox holds it. The first attach always finds the start
/// frame waiting. The runtime reads nothing from an outbox this replaces, so whatever frames it
/// holds must be copied into the new one first.
pub(crate) fn attach(inbox: &Region, outbox: &Region) -> i32 {
    // SAFETY: a `Region` is a live allocation of its length word and `cap` bytes, and it is freed
    // only after a later attach has replaced it (region.rs), so the runtime writes and reads memory
    // this instance owns for as long as it holds the pointers. No reference ever covers that
    // memory, so the runtime's writes break no borrow.
    unsafe { import::attach(inbox.base(), inbox.cap(), outbox.base(), outbox.cap()) }
}

/// Ends the quantum: the runtime applies the outbox, commits, finishing the first `done` frames of
/// the batch it last handed over, and hands over the next batch. With `max_frames` above 0 it
/// returns once at least one frame has been handed over, with how many it wrote into the inbox, or
/// −N when the batch's first frame needs an inbox of at least N bytes (it waits for an attach,
/// which must come before the next wait); `done` is then the whole of the last batch. `u32::MAX`
/// takes everything queued that fits. With `max_frames` 0 it commits, hands nothing over, and
/// returns 0 at the next instant of the clock; `done` is then how many frames of the batch were
/// handled before the one in progress, which must be a timer's firing unless `done` is the whole
/// batch. Only that firing is paused part way: a crash before a later commit finishes it hands it
/// over again, and the frames behind it go as the frames of any crashed quantum do (abi.md).
pub(crate) fn wait(max_frames: u32, done: u32) -> i32 {
    // SAFETY: the runtime writes into the inbox and reads the outbox of the last attach, which are
    // live for the reason `attach` gives.
    unsafe { import::wait(max_frames, done) }
}

/// The value at `collection`/`key`, or `None` when there is no row.
pub(crate) fn get(collection: &str, key: &str) -> Option<Vec<u8>> {
    let mut value = vec![0; GET_FIRST];
    let len = store_get(collection, key, &mut value)?;
    if len > value.len() {
        // The runtime wrote nothing and said how long the value is. Only this instance writes its
        // store, on one thread, so the row cannot change before the second call.
        value = vec![0; len];
        let again = store_get(collection, key, &mut value);
        assert_eq!(
            again,
            Some(len),
            "jamfox: the runtime answered store_get with two lengths for one row; the runtime and this \
             SDK disagree about the ABI, so rebuild the game against this runtime"
        );
    }
    value.truncate(len);
    Some(value)
}

/// Why the runtime refused a row, writing nothing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The value is over the store's limit for a value.
    Value,
    /// The collection's name or the key is over the store's limit for a name.
    Name,
    /// A refusal this SDK does not know, by its code: one a later runtime added, which the ABI
    /// allows within `v0`.
    Other(i32),
}

/// What `store_set` answers when it stored the row, and when it refused one of the two kinds.
const STORED: i32 = 0;
const VALUE_TOO_BIG: i32 = -1;
const NAME_TOO_BIG: i32 = -2;

/// Stores `value` at `collection`/`key`, replacing any row there, unless the runtime refuses a row
/// past its limits, which it says, having written nothing. The limits are the runtime's alone, so
/// that a runtime that raises them needs no new SDK. The runtime faults on a collection whose name
/// begins `jamfox:`.
pub(crate) fn set(collection: &str, key: &str, value: &[u8]) -> Result<(), Refused> {
    // SAFETY: each pointer and length is a live slice, which the runtime only reads, during the
    // call.
    let answer = unsafe {
        import::store_set(
            collection.as_ptr(),
            wire_len(collection.as_bytes()),
            key.as_ptr(),
            wire_len(key.as_bytes()),
            value.as_ptr(),
            wire_len(value),
        )
    };
    stored(answer)
}

/// What `store_set`'s `answer` says. Every refusal is negative, so a negative code this SDK does
/// not know is a refusal still, which a later runtime may add; anything else is an answer no
/// runtime gives.
fn stored(answer: i32) -> Result<(), Refused> {
    match answer {
        STORED => Ok(()),
        VALUE_TOO_BIG => Err(Refused::Value),
        NAME_TOO_BIG => Err(Refused::Name),
        code if code < 0 => Err(Refused::Other(code)),
        other => panic!(
            "jamfox: the runtime answered store_set with {other}, which is no refusal and no \
             success; the runtime and this SDK disagree about the ABI, so rebuild the game \
             against this runtime"
        ),
    }
}

/// Removes `collection`/`key`, and says whether there was a row.
pub(crate) fn delete(collection: &str, key: &str) -> bool {
    // SAFETY: each pointer and length is a live slice, which the runtime only reads, during the
    // call.
    let removed = unsafe {
        import::store_delete(
            collection.as_ptr(),
            wire_len(collection.as_bytes()),
            key.as_ptr(),
            wire_len(key.as_bytes()),
        )
    };
    removed_row(removed)
}

/// What `store_delete`'s `answer` says: 1 for a row removed and 0 for none. Its answers are closed
/// within `v0` (abi.md, Compatibility), so anything else is the runtime and this SDK disagreeing,
/// not a row removed.
fn removed_row(answer: i32) -> bool {
    match answer {
        0 => false,
        1 => true,
        other => disagree(&format!(
            "{other} from store_delete, which is neither 0 nor 1"
        )),
    }
}

/// Removes every row of `collection` whose key starts with `prefix`, and says how many went. An
/// empty prefix empties the collection.
pub(crate) fn delete_prefix(collection: &str, prefix: &str) -> u64 {
    // SAFETY: each pointer and length is a live slice, which the runtime only reads, during the
    // call.
    let removed = unsafe {
        import::store_delete_prefix(
            collection.as_ptr(),
            wire_len(collection.as_bytes()),
            prefix.as_ptr(),
            wire_len(prefix.as_bytes()),
        )
    };
    removed_rows(removed)
}

/// What `store_delete_prefix`'s `answer` says: how many rows went. A count is never negative, and
/// its answers are closed within `v0`, so a negative one is the runtime and this SDK disagreeing.
fn removed_rows(answer: i64) -> u64 {
    u64::try_from(answer).unwrap_or_else(|_| {
        disagree(&format!(
            "{answer} from store_delete_prefix, which is no count of rows"
        ))
    })
}

/// The rows of `collection` whose keys start with `prefix`, in bytewise key order, read a page at
/// a time as the walk reaches them. The walk holds no borrow of the store: each page begins
/// strictly after the last key of the one before, so a row deleted once it has been read changes
/// nothing, and a page already read is handed out as it was read.
pub(crate) fn rows(collection: &str, prefix: &str) -> Rows {
    Rows {
        collection: collection.to_owned(),
        prefix: prefix.to_owned(),
        after: None,
        page: Vec::new().into_iter(),
        page_size: PAGE_FIRST,
        done: false,
    }
}

/// The instant timer `name` was set for, in nanoseconds since the Unix epoch, or `None` when no
/// timer of that name stands. It is the instant the game set, never one a retry moved it to.
pub(crate) fn timer(name: &str) -> Option<u64> {
    get(TIMERS, name).map(|value| instant(name, &value))
}

/// Every standing timer, with the instant it was set for, in bytewise name order.
pub(crate) fn timers() -> Vec<(String, u64)> {
    rows(TIMERS, "")
        .map(|(name, value)| {
            let at = instant(&name, &value);
            (name, at)
        })
        .collect()
}

/// A walk of the store, as `rows` begins it.
pub(crate) struct Rows {
    collection: String,
    prefix: String,
    /// The last key of the last page read; the next page begins strictly after it. `None` until
    /// the first page, since the empty string is a key like any other and cannot mean "the start".
    after: Option<String>,
    /// The rows of the last page read that the walk has not handed out yet.
    page: std::vec::IntoIter<(String, Vec<u8>)>,
    /// How big a page to ask for: grown when one row needs more, and kept for the rest of the walk.
    page_size: usize,
    /// The runtime has said there are no more rows.
    done: bool,
}

impl Iterator for Rows {
    type Item = (String, Vec<u8>);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(row) = self.page.next() {
                return Some(row);
            }
            if self.done {
                return None;
            }
            self.read_page();
        }
    }
}

impl Rows {
    /// Reads the next page. A page that ends the walk sets `done`; a row too big for the page grows
    /// the page and reads nothing, so the next call asks again with room for it.
    fn read_page(&mut self) {
        let mut page = vec![0; self.page_size];
        let (after, resume) = match &self.after {
            Some(after) => (after.as_str(), 1),
            None => ("", 0),
        };
        // SAFETY: each pointer and length is a live slice during the call. The runtime only reads
        // the texts, and writes at most `page.len()` bytes into `page`, which nothing else borrows.
        let written = unsafe {
            import::store_list(
                self.collection.as_ptr(),
                wire_len(self.collection.as_bytes()),
                self.prefix.as_ptr(),
                wire_len(self.prefix.as_bytes()),
                after.as_ptr(),
                wire_len(after.as_bytes()),
                resume,
                page.as_mut_ptr(),
                wire_len(&page),
            )
        };
        match written {
            0 => self.done = true,
            needed if needed < 0 => {
                let needed = needed.unsigned_abs() as usize;
                if needed <= self.page_size {
                    // Asking again with the same page would get the same answer for ever.
                    disagree(&format!(
                        "a row it said needs {needed} bytes, which the {}-byte page had",
                        self.page_size
                    ))
                }
                self.page_size = needed;
            }
            written => {
                let written = written as usize;
                if written > page.len() {
                    disagree("more bytes than the page holds")
                }
                page.truncate(written);
                let rows = parse_page(&page);
                self.after = rows.last().map(|(key, _)| key.clone());
                self.page = rows.into_iter();
            }
        }
    }
}

/// The rows of one page of `store_list`: each a list's entry, a little-endian `u32` length and
/// then a key and a value, each behind a `u32` length of its own. The runtime writes only whole rows, and a key is UTF-8 because the runtime refuses
/// any other, so anything else here is the runtime and this SDK disagreeing about the ABI.
fn parse_page(mut page: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut rows = Vec::new();
    while !page.is_empty() {
        // A row is a list's entry, its key and its value, and after them whatever a newer runtime
        // appended to every row, which is passed over.
        let mut row = take_field(&mut page);
        let key = take_field(&mut row);
        let value = take_field(&mut row);
        let key =
            String::from_utf8(key.to_vec()).unwrap_or_else(|_| disagree("a key that is not UTF-8"));
        rows.push((key, value.to_vec()));
    }
    rows
}

/// The first length-prefixed field of `page`, which moves past it.
fn take_field<'p>(page: &mut &'p [u8]) -> &'p [u8] {
    let Some((len, rest)) = page.split_first_chunk::<4>() else {
        disagree("a row cut short in its length")
    };
    let len = u32::from_le_bytes(*len) as usize;
    let Some((field, rest)) = rest.split_at_checked(len) else {
        disagree("a row cut short in its key or value")
    };
    *page = rest;
    field
}

/// A timer's row, read as the instant it was set for: its first eight bytes, and whatever a newer
/// runtime appended after them passed over.
fn instant(name: &str, value: &[u8]) -> u64 {
    let Some((at, _)) = value.split_first_chunk::<8>() else {
        disagree(&format!(
            "timer {name:?} with a row of {} bytes, too short for an 8-byte instant",
            value.len()
        ))
    };
    u64::from_le_bytes(*at)
}

fn disagree(what: &str) -> ! {
    panic!(
        "jamfox: the runtime's store answered with {what}; the runtime and this SDK disagree about the \
         ABI, so rebuild the game against this runtime"
    )
}

/// The ABI's length for `bytes`. A wasm32 slice is never longer than a `u32` can say; on any other
/// target the import is a stand-in that panics before reading it.
fn wire_len(bytes: &[u8]) -> u32 {
    bytes.len() as u32
}

/// `store_get` into `value`: `None` when there is no row, and otherwise the value's length, which
/// the runtime wrote into `value` only if it fits.
fn store_get(collection: &str, key: &str, value: &mut [u8]) -> Option<usize> {
    // SAFETY: each pointer and length is a live slice during the call. The runtime only reads the
    // texts, and writes at most `value.len()` bytes into `value`, which nothing else borrows.
    let len = unsafe {
        import::store_get(
            collection.as_ptr(),
            wire_len(collection.as_bytes()),
            key.as_ptr(),
            wire_len(key.as_bytes()),
            value.as_mut_ptr(),
            wire_len(value),
        )
    };
    got(len)
}

/// What `store_get`'s `answer` says: `None` for -1, no row, and otherwise the value's length. Its
/// answers are closed within `v0`, so another negative is the runtime and this SDK disagreeing, not
/// a row that is absent.
fn got(answer: i32) -> Option<usize> {
    match answer {
        -1 => None,
        // A stored length always fits in an i32.
        len => Some(usize::try_from(len).unwrap_or_else(|_| {
            disagree(&format!(
                "{len} from store_get, which is no length and not -1"
            ))
        })),
    }
}

/// Moves the test's clock `nanos` forward, through `jamfox:test.advance`, which only `jamfox exec`
/// grants: a module that calls this is refused by `jamfox build` and by the servers. Or says why it
/// stopped short: a crash on the way, in a world the test plays, that nothing allowed.
pub(crate) fn advance(nanos: u64) -> Result<(), String> {
    // SAFETY: the input is a live slice, which the runtime only reads, during the call.
    test_call(&nanos.to_le_bytes(), |input, len| unsafe {
        test_import::advance(input, len)
    })
    .map(drop)
}

/// Mounts the assets of the actor type `actor_type` at the test's root, through
/// `jamfox:test.assets`, or says why the runtime would not: a type the game lacks, or a test not
/// run by `jamfox test`.
pub(crate) fn mount_assets(actor_type: &str) -> Result<(), String> {
    // SAFETY: the input is a live slice, which the runtime only reads, during the call.
    test_call(actor_type.as_bytes(), |input, len| unsafe {
        test_import::assets(input, len)
    })
    .map(drop)
}

/// Tells the runtime a test is making a `Store`, through `jamfox:test.store`, which answers
/// nothing: what it does is make the module import it, which only `jamfox exec` grants.
pub(crate) fn test_store() {
    // SAFETY: the input is an empty live slice.
    let made = test_call(&[], |input, len| unsafe { test_import::store(input, len) });
    if let Err(why) = made {
        panic!("jamfox: the runtime refused a test's store: {why}");
    }
}

/// Calls `jamfox:test.worlds` with `input`, a JSON object whose `call` says what to do, and answers
/// its JSON answer, or why the runtime refused what the test asked.
pub(crate) fn worlds(input: &[u8]) -> Result<Vec<u8>, String> {
    // SAFETY: the input is a live slice, which the runtime only reads, during the call.
    test_call(input, |input, len| unsafe {
        test_import::worlds(input, len)
    })
}

/// Calls a `jamfox:test` function with `input` and copies out its result with `take`: what the call
/// answers, or why the runtime refused what the test asked. The call is made once whatever its
/// result's length: `take` hands the same result over as often as asked, so a buffer too small is
/// replaced and `take` asked again, never the call. A result begins with a byte, 0 for an answer
/// and 1 for a refusal, whose text follows.
fn test_call(input: &[u8], call: impl FnOnce(*const u8, u32) -> i32) -> Result<Vec<u8>, String> {
    let len = call(input.as_ptr(), wire_len(input));
    let mut result = vec![0; usize::try_from(len).expect("a result's length is never negative")];
    // SAFETY: the buffer is a live allocation of its length, which the runtime writes only during
    // the call, and only when the result fits it, as it does here.
    let taken = unsafe { test_import::take(result.as_mut_ptr(), wire_len(&result)) };
    assert_eq!(
        taken, len,
        "jamfox: the runtime answered jamfox:test.take with another length than its call; the runtime and \
         this SDK disagree about the ABI, so rebuild the test against this runtime"
    );
    match result.split_first() {
        Some((0, answer)) => Ok(answer.to_vec()),
        Some((1, why)) => Err(String::from_utf8_lossy(why).into_owned()),
        _ => panic!(
            "jamfox: the runtime answered a jamfox:test call with no status byte; the runtime and this \
             SDK disagree about the ABI, so rebuild the test against this runtime"
        ),
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "wasi"))]
mod test_import {
    #[link(wasm_import_module = "jamfox:test")]
    unsafe extern "C" {
        pub(super) fn advance(input: *const u8, input_len: u32) -> i32;
        pub(super) fn assets(input: *const u8, input_len: u32) -> i32;
        pub(super) fn store(input: *const u8, input_len: u32) -> i32;
        pub(super) fn worlds(input: *const u8, input_len: u32) -> i32;
        pub(super) fn take(result: *mut u8, capacity: u32) -> i32;
    }
}

/// Fills `bytes` with random bytes, from WASI's `random_get`, which the runtime grants every guest.
pub(crate) fn random(bytes: &mut [u8]) {
    let len = u32::try_from(bytes.len()).expect("a wasm32 buffer's length fits in a u32");
    // SAFETY: the runtime writes exactly `len` bytes at the pointer, which `bytes` owns.
    let errno = unsafe { wasi::random_get(bytes.as_mut_ptr(), len) };
    assert_eq!(
        errno, 0,
        "jamfox: random_get failed with WASI errno {errno}"
    );
}

#[cfg(all(target_arch = "wasm32", target_os = "wasi"))]
mod wasi {
    #[link(wasm_import_module = "wasi_snapshot_preview1")]
    unsafe extern "C" {
        pub(super) fn random_get(buf: *mut u8, len: u32) -> i32;
    }
}

/// Native code draws from the system's randomness, so that a game's native tests can make keys.
#[cfg(not(all(target_arch = "wasm32", target_os = "wasi")))]
mod wasi {
    use std::hash::{BuildHasher, RandomState};

    pub(super) unsafe fn random_get(buf: *mut u8, len: u32) -> i32 {
        // SAFETY: the caller's buffer is `len` bytes, as the import's is.
        let bytes = unsafe { std::slice::from_raw_parts_mut(buf, len as usize) };
        for chunk in bytes.chunks_mut(8) {
            let word = RandomState::new().hash_one(0u8).to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        0
    }
}

/// Stand-ins with the imports' signatures, for every target with no runtime to call. They are
/// `unsafe` only so that one call site serves both.
#[cfg(not(all(target_arch = "wasm32", target_os = "wasi")))]
mod test_import {
    pub(super) unsafe fn advance(_: *const u8, _: u32) -> i32 {
        outside("advance")
    }

    pub(super) unsafe fn assets(_: *const u8, _: u32) -> i32 {
        outside("assets")
    }

    pub(super) unsafe fn store(_: *const u8, _: u32) -> i32 {
        outside("store")
    }

    pub(super) unsafe fn worlds(_: *const u8, _: u32) -> i32 {
        outside("worlds")
    }

    pub(super) unsafe fn take(_: *mut u8, _: u32) -> i32 {
        outside("take")
    }

    fn outside(import: &str) -> ! {
        panic!(
            "jamfox: jamfox:test.{import} exists only in a test that jamfox exec runs; build for \
             wasm32-wasip1 and run it with jamfox test"
        )
    }
}

/// The imports, as the runtime declares them. Every pointer and length is an i32 on the wire.
#[cfg(all(target_arch = "wasm32", target_os = "wasi"))]
mod import {
    #[link(wasm_import_module = "jamfox:v0")]
    unsafe extern "C" {
        pub(super) fn attach(
            inbox: *mut u8,
            inbox_cap: u32,
            outbox: *mut u8,
            outbox_cap: u32,
        ) -> i32;
        pub(super) fn wait(max_frames: u32, done: u32) -> i32;
        pub(super) fn store_get(
            collection: *const u8,
            collection_len: u32,
            key: *const u8,
            key_len: u32,
            value: *mut u8,
            capacity: u32,
        ) -> i32;
        pub(super) fn store_set(
            collection: *const u8,
            collection_len: u32,
            key: *const u8,
            key_len: u32,
            value: *const u8,
            value_len: u32,
        ) -> i32;
        pub(super) fn store_delete(
            collection: *const u8,
            collection_len: u32,
            key: *const u8,
            key_len: u32,
        ) -> i32;
        // The parameter list is the import's signature, one parameter per i32 on the wire.
        #[allow(clippy::too_many_arguments)]
        pub(super) fn store_list(
            collection: *const u8,
            collection_len: u32,
            prefix: *const u8,
            prefix_len: u32,
            after: *const u8,
            after_len: u32,
            resume: u32,
            page: *mut u8,
            capacity: u32,
        ) -> i32;
        pub(super) fn store_delete_prefix(
            collection: *const u8,
            collection_len: u32,
            prefix: *const u8,
            prefix_len: u32,
        ) -> i64;
    }
}

/// Stand-ins with the imports' signatures, for every target with no runtime to call. They are
/// `unsafe` only so that one call site serves both.
#[cfg(not(all(target_arch = "wasm32", target_os = "wasi")))]
mod import {
    pub(super) unsafe fn attach(_: *mut u8, _: u32, _: *mut u8, _: u32) -> i32 {
        outside("attach")
    }

    pub(super) unsafe fn wait(_: u32, _: u32) -> i32 {
        outside("wait")
    }

    pub(super) unsafe fn store_get(
        _: *const u8,
        _: u32,
        _: *const u8,
        _: u32,
        _: *mut u8,
        _: u32,
    ) -> i32 {
        outside("store_get")
    }

    pub(super) unsafe fn store_set(
        _: *const u8,
        _: u32,
        _: *const u8,
        _: u32,
        _: *const u8,
        _: u32,
    ) -> i32 {
        outside("store_set")
    }

    pub(super) unsafe fn store_delete(_: *const u8, _: u32, _: *const u8, _: u32) -> i32 {
        outside("store_delete")
    }

    // The parameter list is the import's signature, one parameter per i32 on the wire.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn store_list(
        _: *const u8,
        _: u32,
        _: *const u8,
        _: u32,
        _: *const u8,
        _: u32,
        _: u32,
        _: *mut u8,
        _: u32,
    ) -> i32 {
        outside("store_list")
    }

    pub(super) unsafe fn store_delete_prefix(_: *const u8, _: u32, _: *const u8, _: u32) -> i64 {
        outside("store_delete_prefix")
    }

    fn outside(import: &str) -> ! {
        panic!(
            "jamfox: jamfox:v0.{import} exists only inside a Jamfox runtime; build for wasm32-wasip1"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_set_answers_a_refusal_it_does_not_know_as_one() {
        assert_eq!(stored(STORED), Ok(()));
        assert_eq!(stored(VALUE_TOO_BIG), Err(Refused::Value));
        assert_eq!(stored(NAME_TOO_BIG), Err(Refused::Name));
        assert_eq!(stored(-3), Err(Refused::Other(-3)));
        assert_eq!(stored(i32::MIN), Err(Refused::Other(i32::MIN)));
    }

    #[test]
    #[should_panic(expected = "which is no refusal and no success")]
    fn store_set_answering_above_zero_is_an_abi_disagreement() {
        let _ = stored(1);
    }

    /// A row as the runtime writes it: an entry holding the key and the value, and `appended`
    /// after them.
    fn row_with(key: &[u8], value: &[u8], appended: &[u8]) -> Vec<u8> {
        let mut fields = (key.len() as u32).to_le_bytes().to_vec();
        fields.extend_from_slice(key);
        fields.extend_from_slice(&(value.len() as u32).to_le_bytes());
        fields.extend_from_slice(value);
        fields.extend_from_slice(appended);
        let mut row = (fields.len() as u32).to_le_bytes().to_vec();
        row.extend_from_slice(&fields);
        row
    }

    fn row(key: &[u8], value: &[u8]) -> Vec<u8> {
        row_with(key, value, b"")
    }

    /// A field a newer runtime appends to every row is passed over.
    #[test]
    fn a_row_with_a_field_appended_reads_as_its_key_and_value() {
        let page = [row_with(b"a", b"1", &[7; 12]), row(b"b", b"2")].concat();
        assert_eq!(
            parse_page(&page),
            [
                ("a".to_owned(), b"1".to_vec()),
                ("b".to_owned(), b"2".to_vec())
            ]
        );
    }

    #[test]
    fn a_page_reads_as_its_rows_in_order() {
        let page = [
            row(b"", b"empty key"),
            row(b"a", b""),
            row("ü".as_bytes(), b"{}"),
        ]
        .concat();
        let rows = parse_page(&page);
        assert_eq!(
            rows,
            [
                (String::new(), b"empty key".to_vec()),
                ("a".to_owned(), Vec::new()),
                ("ü".to_owned(), b"{}".to_vec()),
            ]
        );
        assert_eq!(parse_page(&[]), []);
    }

    #[test]
    #[should_panic(expected = "a row cut short in its key or value")]
    fn a_page_cut_short_in_a_value_panics() {
        let page = row(b"key", b"value");
        parse_page(&page[..page.len() - 1]);
    }

    #[test]
    #[should_panic(expected = "a row cut short in its length")]
    fn a_page_cut_short_in_a_length_panics() {
        let page = row(b"key", b"value");
        parse_page(&page[..2]);
    }

    #[test]
    #[should_panic(expected = "a key that is not UTF-8")]
    fn a_key_that_is_not_utf8_panics() {
        parse_page(&row(&[0xff], b"1"));
    }

    #[test]
    fn store_get_answers_absent_only_for_minus_one() {
        assert_eq!(got(-1), None);
        assert_eq!(got(0), Some(0));
        assert_eq!(got(4096), Some(4096));
    }

    #[test]
    #[should_panic(expected = "-2 from store_get, which is no length and not -1")]
    fn store_get_answering_another_negative_is_an_abi_disagreement() {
        got(-2);
    }

    #[test]
    fn store_delete_answers_whether_a_row_went() {
        assert!(!removed_row(0));
        assert!(removed_row(1));
    }

    #[test]
    #[should_panic(expected = "-1 from store_delete, which is neither 0 nor 1")]
    fn store_delete_answering_a_negative_is_an_abi_disagreement() {
        removed_row(-1);
    }

    #[test]
    fn store_delete_prefix_answers_how_many_rows_went() {
        assert_eq!(removed_rows(0), 0);
        assert_eq!(removed_rows(7), 7);
    }

    #[test]
    #[should_panic(expected = "-1 from store_delete_prefix, which is no count of rows")]
    fn store_delete_prefix_answering_a_negative_is_an_abi_disagreement() {
        removed_rows(-1);
    }

    #[test]
    fn a_timer_row_is_its_instant_in_little_endian_nanoseconds() {
        assert_eq!(instant("t", &123u64.to_le_bytes()), 123);
        assert_eq!(instant("t", &u64::MAX.to_le_bytes()), u64::MAX);
    }

    /// Bytes a newer runtime appends to a timer's row after its instant are passed over.
    #[test]
    fn a_timer_row_with_bytes_appended_is_its_instant() {
        let row = [&123u64.to_le_bytes()[..], &[1, 2, 3, 4]].concat();
        assert_eq!(instant("t", &row), 123);
    }

    #[test]
    #[should_panic(expected = "timer \"t\" with a row of 7 bytes")]
    fn a_timer_row_too_short_panics() {
        instant("t", &[0; 7]);
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "wasi")))]
    #[test]
    #[should_panic(expected = "jamfox:v0.store_get exists only inside a Jamfox runtime")]
    fn outside_a_runtime_each_import_panics_saying_so() {
        get("collection", "key");
    }
}
