//! The inbox and the outbox: the two buffers in this instance's memory that the runtime writes and
//! reads between calls. With `sys` and `frame`, this module is the ABI.
//!
//! A buffer is a `u32` length word, little-endian, then `cap` bytes of frames. The runtime writes
//! the inbox and its word at `attach` and `wait`, and reads the outbox at `wait`, then zeroes its
//! word. So no reference ever covers a buffer: a `Region` is touched only through raw pointers, by
//! `read_len`, `write_len`, `copy_out`, `write_at` and `copy_frames`, and nothing assumes that
//! bytes the runtime may have written since are the ones it last saw.
//!
//! The runtime keeps the pointers of the last `attach` until another replaces them. So a region is
//! freed only by `Buffers`, once the attach that replaced it has returned, and never when it is
//! dropped: a region dropped any other way is leaked, which is safe, where freeing it could leave
//! the runtime writing into memory that is no longer an inbox.

use std::alloc::{self, Layout};
use std::ops::Range;
use std::ptr::{self, NonNull};

use crate::sys;

/// The capacity of the first inbox and the first outbox: room for the largest command the socket
/// protocol admits, so a game whose frames stay that size never moves.
const FIRST_CAP: u32 = 128 * 1024;

/// The bytes of the length word in front of a buffer's frames.
const LEN_WORD: usize = 4;

/// The inbox and the outbox the runtime holds: the pair the last `attach` handed it.
pub(crate) struct Buffers {
    inbox: Region,
    outbox: Region,
}

impl Buffers {
    /// Allocates the first inbox and outbox and attaches them. Returns them with what the attach
    /// answered: 1 once the runtime's `Start` is in the inbox, or −N when it needs an inbox of N
    /// bytes.
    pub(crate) fn attach() -> (Buffers, i32) {
        let buffers = Buffers {
            inbox: Region::new(FIRST_CAP),
            outbox: Region::new(FIRST_CAP),
        };
        let answer = sys::attach(&buffers.inbox, &buffers.outbox);
        (buffers, answer)
    }

    /// Moves to an inbox that holds at least `needed` bytes of frames, attaches it beside the
    /// outbox, and frees the old inbox once that attach has returned. Returns what the attach
    /// answered, as `sys::attach` says: 1 once the frame that was waiting for room is in the new
    /// inbox.
    pub(crate) fn grow_inbox(&mut self, needed: u32) -> i32 {
        let inbox = Region::new(grown(self.inbox.cap, needed));
        let answer = sys::attach(&inbox, &self.outbox);
        std::mem::replace(&mut self.inbox, inbox).free();
        answer
    }

    /// Moves to an outbox that holds at least `needed` bytes of frames, with the frames the old one
    /// holds copied into it, attaches it beside the inbox, and frees the old outbox once that
    /// attach has returned. Returns what the attach answered. The runtime reads nothing from the
    /// outbox an attach replaces, and applies an outbox only at a `wait`, so the frames go with
    /// the move, and the quantum keeps them all for its `wait`.
    pub(crate) fn grow_outbox(&mut self, needed: u32) -> i32 {
        let mut outbox = Region::new(grown(self.outbox.cap, needed));
        outbox.copy_frames(&self.outbox);
        let answer = sys::attach(&self.inbox, &outbox);
        std::mem::replace(&mut self.outbox, outbox).free();
        answer
    }

    /// The inbox, to read what the runtime handed over.
    pub(crate) fn inbox(&self) -> &Region {
        &self.inbox
    }

    /// The outbox, to write frames into.
    pub(crate) fn outbox(&mut self) -> &mut Region {
        &mut self.outbox
    }

    /// The first inbox and outbox, attached to nothing, for tests of what writes into them. No
    /// runtime holds them, so dropping them leaks them, as dropping any region does.
    #[cfg(test)]
    pub(crate) fn unattached() -> Buffers {
        Buffers {
            inbox: Region::new(FIRST_CAP),
            outbox: Region::new(FIRST_CAP),
        }
    }
}

/// The capacity to move to when a buffer of `cap` bytes cannot hold `needed`: at least `needed`,
/// and at least double the old one, so a game whose frames keep growing moves a few times rather
/// than once a frame. The bigger buffer is kept for the instance's life.
fn grown(cap: u32, needed: u32) -> u32 {
    needed.max(cap.saturating_mul(2))
}

/// One buffer: its length word, then `cap` bytes, in an allocation of its own.
pub(crate) struct Region {
    /// The length word's address, 4-aligned; the frames follow it.
    base: NonNull<u8>,
    cap: u32,
}

impl Region {
    /// A region of `cap` bytes, zeroed, its length word included.
    fn new(cap: u32) -> Region {
        let layout = layout(cap);
        // SAFETY: the layout's size is at least the length word, never zero.
        let base = unsafe { alloc::alloc_zeroed(layout) };
        let Some(base) = NonNull::new(base) else {
            alloc::handle_alloc_error(layout)
        };
        Region { base, cap }
    }

    /// The address the runtime is given: the length word's.
    pub(crate) fn base(&self) -> *mut u8 {
        self.base.as_ptr()
    }

    /// How many bytes of frames the region holds behind its length word.
    pub(crate) fn cap(&self) -> u32 {
        self.cap
    }

    /// The length word: how many bytes of frames the buffer holds.
    pub(crate) fn read_len(&self) -> u32 {
        // SAFETY: the word is the allocation's first four bytes, and `[u8; 4]` needs no alignment.
        u32::from_le_bytes(unsafe { self.base.cast::<[u8; 4]>().read() })
    }

    /// Sets the length word. A length past the capacity is a bug in this SDK.
    pub(crate) fn write_len(&mut self, len: u32) {
        assert!(
            len <= self.cap,
            "jamfox: a buffer's length word set to {len}, past its {}-byte capacity",
            self.cap
        );
        // SAFETY: the word is the allocation's first four bytes, and `[u8; 4]` needs no alignment.
        unsafe { self.base.cast::<[u8; 4]>().write(len.to_le_bytes()) }
    }

    /// A copy of the frames' bytes at `range`, counted from just after the length word. A range
    /// past the capacity is a bug in this SDK.
    pub(crate) fn copy_out(&self, range: Range<u32>) -> Vec<u8> {
        assert!(
            range.start <= range.end && range.end <= self.cap,
            "jamfox: a read of bytes {range:?} of a buffer of {} bytes",
            self.cap
        );
        let len = (range.end - range.start) as usize;
        let mut out = Vec::with_capacity(len);
        // SAFETY: the range lies inside the region's frames, which are initialised (zeroed when
        // allocated, and written since only by this module and the runtime); `out` has room for
        // `len` bytes and is a separate allocation.
        unsafe {
            ptr::copy_nonoverlapping(
                self.frames().add(range.start as usize),
                out.as_mut_ptr(),
                len,
            );
            out.set_len(len);
        }
        out
    }

    /// Writes `bytes` into the frames at `offset`, counted from just after the length word. A
    /// write past the capacity is a bug in this SDK.
    pub(crate) fn write_at(&mut self, offset: u32, bytes: &[u8]) {
        let end = u32::try_from(bytes.len())
            .ok()
            .and_then(|len| offset.checked_add(len));
        assert!(
            end.is_some_and(|end| end <= self.cap),
            "jamfox: a write of {} bytes at {offset} into a buffer of {} bytes",
            bytes.len(),
            self.cap
        );
        // SAFETY: the bytes land inside the region's frames, and `bytes` cannot overlap them, since
        // no reference into a region is ever made.
        unsafe {
            ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                self.frames().add(offset as usize),
                bytes.len(),
            )
        }
    }

    /// Copies the frames `from` holds, as its length word says, to the start of this region's, and
    /// sets this region's length word to say so. Frames that do not fit, or a length word past
    /// `from`'s capacity, are a bug in this SDK.
    fn copy_frames(&mut self, from: &Region) {
        let len = from.read_len();
        assert!(
            len <= from.cap && len <= self.cap,
            "jamfox: {len} bytes of frames copied from a buffer of {} bytes into one of {}",
            from.cap,
            self.cap
        );
        // SAFETY: both ranges lie inside their regions' frames, which are initialised, and the two
        // are separate allocations, since no two regions share one.
        unsafe { ptr::copy_nonoverlapping(from.frames(), self.frames(), len as usize) }
        self.write_len(len);
    }

    /// The address of the first byte after the length word.
    fn frames(&self) -> *mut u8 {
        // SAFETY: the allocation is at least the length word long, so this is in it or one past it.
        unsafe { self.base.as_ptr().add(LEN_WORD) }
    }

    /// Deallocates the region. Only `Buffers` calls it, once an attach has replaced the region,
    /// since the runtime never touches a buffer it no longer holds.
    fn free(self) {
        // SAFETY: `base` came from `alloc_zeroed` with this same layout, and is freed only here,
        // once, since `free` takes the region by value.
        unsafe { alloc::dealloc(self.base.as_ptr(), layout(self.cap)) }
    }
}

/// The allocation for a region of `cap` bytes: the length word, then the frames, 4-aligned so the
/// word is. No allocation is bigger than `isize::MAX` bytes, which is 2 GiB on wasm32.
fn layout(cap: u32) -> Layout {
    (cap as usize)
        .checked_add(LEN_WORD)
        .and_then(|size| Layout::from_size_align(size, 4).ok())
        .unwrap_or_else(|| {
            panic!("jamfox: a buffer of {cap} bytes is more than this instance's memory can hold")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_region_is_zeroed_and_holds_no_frames() {
        let region = Region::new(64);
        assert_eq!(region.read_len(), 0);
        assert_eq!(region.copy_out(0..64), vec![0; 64]);
    }

    #[test]
    fn the_length_word_is_little_endian_in_front_of_the_frames() {
        let mut region = Region::new(0x0102);
        region.write_len(0x0102);
        region.write_at(0, &[9; 4]);
        assert_eq!(region.read_len(), 0x0102);
        // SAFETY: the region is 4 + 0x0102 bytes long, and nothing else refers to it.
        let start = unsafe { std::slice::from_raw_parts(region.base(), 8) };
        assert_eq!(start, [0x02, 0x01, 0, 0, 9, 9, 9, 9]);
    }

    #[test]
    fn bytes_written_at_an_offset_read_back_from_it() {
        let mut region = Region::new(16);
        region.write_at(5, b"frame");
        assert_eq!(region.copy_out(4..11), b"\0frame\0");
        assert_eq!(region.copy_out(16..16), Vec::<u8>::new());
    }

    #[test]
    #[should_panic(expected = "a write of 6 bytes at 11 into a buffer of 16 bytes")]
    fn a_write_past_the_capacity_panics() {
        Region::new(16).write_at(11, b"frames");
    }

    #[test]
    #[should_panic(expected = "a read of bytes 8..17 of a buffer of 16 bytes")]
    fn a_read_past_the_capacity_panics() {
        Region::new(16).copy_out(8..17);
    }

    #[test]
    #[should_panic(expected = "length word set to 17, past its 16-byte capacity")]
    fn a_length_past_the_capacity_panics() {
        Region::new(16).write_len(17);
    }

    #[test]
    fn frames_copied_into_a_bigger_region_keep_their_bytes_and_their_length() {
        let mut small = Region::new(8);
        small.write_at(0, b"framesXX");
        small.write_len(6);
        let mut big = Region::new(16);

        big.copy_frames(&small);

        assert_eq!(big.read_len(), 6);
        assert_eq!(big.copy_out(0..16), b"frames\0\0\0\0\0\0\0\0\0\0");
    }

    #[test]
    #[should_panic(expected = "8 bytes of frames copied from a buffer of 8 bytes into one of 4")]
    fn frames_that_do_not_fit_the_region_they_are_copied_into_panic() {
        let mut full = Region::new(8);
        full.write_len(8);
        Region::new(4).copy_frames(&full);
    }

    #[test]
    fn a_buffer_grows_to_what_is_needed_and_at_least_doubles() {
        assert_eq!(grown(128, 129), 256);
        assert_eq!(grown(128, 1000), 1000);
        assert_eq!(grown(u32::MAX - 1, 1), u32::MAX);
    }
}
