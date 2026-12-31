---
title: Errors
description: Every error type of the SDK - Error, Decline, Refusal, Misuse with each of its variants and the call that returns it, Unhandled and Undelivered - and the crashes and failed starts the SDK causes itself, with the lines it writes to stderr.
---

| Type                  | What it is                                               | Where it arises                          |
| --------------------- | -------------------------------------------------------- | ---------------------------------------- |
| `Error`               | what `start` and `resume` fail with                      | [The Actor trait](/actor/#error)         |
| `Decline`             | a `start`'s error that ends the actor at once            | [Ending an actor](/ending/#declining-a-key) |
| `Refusal`             | a refused command or message                             | [Commands and refusals](/commands/#refusals) |
| `Misuse`              | a call the game made that the SDK or runtime refused     | below                                    |
| `Unhandled`           | why a message to another actor did not run               | [Messages](/messages/#when-a-message-does-not-run) |
| `Reason`              | the receiver's reason in `Unhandled::Refused`            | [Messages](/messages/#when-a-message-does-not-run) |
| `test::Undelivered`   | why a test's command did not run or never got through    | [Testing](/testing/#undelivered)         |

## Misuse

A call the game made that the SDK or the runtime refused as the game's own doing, so the call did
nothing. Every such fault that a game can handle comes back as a `Result` with `Misuse` as its
error. Its `Display` is a sentence saying what went wrong and what to do instead. It is
`#[non_exhaustive]`, so a `match` needs an arm for the rest, and it implements `std::error::Error`,
so `?` turns it into an [`Error`](/actor/#error) in `start` and `resume`.

| Variant              | Fields                          | Returned by                                     | When                                                                 |
| -------------------- | ------------------------------- | ----------------------------------------------- | -------------------------------------------------------------------- |
| `ValueTooBig`        | `collection`, `key`, `size`     | `Store::set`                                    | the value is more than the store keeps in one row, 4 KiB             |
| `NameTooLong`        | `collection`, `key` (sizes)     | `Store::set`, `Ctx::set_repeating_timer`        | the collection's name or the key, or the timer's name, is past 256 bytes |
| `ReservedCollection` | `collection`                    | `Store::set`, `delete`, `delete_prefix`         | the collection's name begins `sdk:` or `jamfox:`                     |
| `Unwritable`         | `what`, `reason`                | `Store::set`, the sends, `Stub::new`            | serde could not write the value, the message or a `json` key         |
| `ValueDoesNotFit`    | `collection`, `key`, `ty`, `reason` | `Store::get`, `Store::list`                 | the stored value does not read as the type asked for                 |
| `Refused`            | `collection`, `key`, `code`     | `Store::set`, `Ctx::set_repeating_timer`        | the runtime refused the row for a reason this build does not know    |
| `KindTooLong`        | `kind`, `size`, `limit`         | the sends                                       | the message's kind is past `KIND_LIMIT`, 256 bytes                   |
| `PayloadTooBig`      | `kind`, `size`, `limit`         | the sends                                       | the payload is past `PAYLOAD_LIMIT`, 64 KiB                          |
| `MetaTooBig`         | `kind`, `size`, `limit`         | `Ctx::send_to_with`                             | the meta is past `META_LIMIT`, 256 bytes                             |
| `NoKind`             | `what`                          | the sends                                       | the value has no name to be its kind, such as a number or a `Vec`    |
| `EmptyKind`          |                                 | the sends                                       | the kind is empty, as `#[serde(rename = "")]` makes it               |
| `ZeroPeriod`         | `timer`                         | `Timer::repeat`, `Ctx::set_repeating_timer`     | the period is zero                                                   |
| `NotAKey`            | `actor_type`, `key`             | `Stub::new`, `RustName::new`                    | the key's text is not 1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_`    |
| `KeyUnread`          | `actor_type`, `key`             | `Stub::new`, `RustName::new`                    | the key type does not read back the key it writes                    |
| `NotAPlayerId`       | `size`, `limit`                 | `PlayerId`'s `FromStr` and `TryFrom<String>`    | the text is empty or longer than 64 bytes                            |

"The sends" are `Ctx::send`, `send_all`, `send_to` and `send_to_with`. The store's limits are the
runtime's, which the SDK does not copy
([Limits](https://docs.jamfox.com/concepts/limits/#store-and-state)).

Some of the sentences, as `Display` writes them:

```rust
use jamfox::{Misuse, PlayerId};

jamfox::actor_types! { Table = "table": jamfox::Nothing, key String; }

fn main() {
    assert_eq!(
        Table::new("table 7").unwrap_err().to_string(),
        "\"table 7\" cannot be the key of a table actor: a key is 1 to 64 of A-Z, a-z, 0-9, - and _"
    );
    let misuse = "".parse::<PlayerId>().unwrap_err();
    assert_eq!(misuse, Misuse::NotAPlayerId { size: 0, limit: 64 });
    assert_eq!(
        misuse.to_string(),
        "text of 0 bytes is no player id, which is 1 to 64 bytes; a player's id comes from their \
         connection, or back from a row keyed by one"
    );
}
```

Handle a `Misuse` where the value can grow with the game, a list of players say: send something
smaller, or split it into rows. `expect` it only where the value is bounded by construction, and
never in a timer's handler on a value that can grow ([Timers](/timers/#a-firing)).

## Refusal

`Pending::refuse` and `Pending::check` make one, and only they can, so only a command or message not
yet accepted can be refused. `on_command` and `on_message` return it as `Err`, before `accept()`
([Crashes the SDK causes](#crashes-the-sdk-causes)). It is `#[must_use]`.

## Crashes the SDK causes

Some faults have no caller to hand an error to. The SDK then panics, which crashes the quantum
([State: What a crash loses](https://docs.jamfox.com/concepts/state/#what-a-crash-loses)), or fails
the start, which writes `jamfox: start failed: <why>` to stderr and keeps nothing the start did.

It crashes the quantum when:

- a `Snapshot` actor's state is too big to save, past 4 KiB: `jamfox: the state is <n> bytes of
  MessagePack, over the store's limit for a value, so it cannot be saved; …`;
- a `Snapshot` actor's state would not read back as its type, such as a field skipped when saving
  without `#[serde(default)]`;
- a timer's name is too long for the SDK to keep a handler's change to its own timer across a part
  way commit ([Timers: Work in parts](/timers/#work-in-parts)); give the timer a shorter name;
- `on_command` or `on_message` returns `Err` after `accept()`: `jamfox: on_command returned Err
  after accept() had taken the command, which can no longer be refused, so the quantum crashes and
  keeps nothing it did; refuse before accept(), and return Ok(()) after it`
  ([Commands and refusals: Refusing after accepting](/commands/#refusing-after-accepting));
- the runtime is older than the SDK and does not take a command's answer: `jamfox: the runtime
  running this actor is older than its SDK: …; update the jamfox command to its latest release`.
  It comes at the first refusal or command that did not run, which was taken as handled
  ([Commands and refusals: Refusals](/commands/#refusals)).

It fails every start when:

- `Command` or the `Message` is not a plain enum in serde's default representation;
- the name `actor_types!` gives the actor type is not the one `jamfox.toml` gives it;
- a `Snapshot` actor's saved state no longer reads as its type: give fields added since
  `#[serde(default)]`;
- a `Snapshot` actor's state straight out of `start` is too big to save;
- `start` or `resume` returns an `Err` that is not a `Decline`.

## The SDK's lines on stderr

The SDK's own lines on stderr begin `jamfox: `. They say why a start failed, why an actor ended at
once, or that Jamfox handed over something this build cannot read, which the SDK passes over while
it handles the rest of the batch; a line that advises rebuilding the game against the runtime means
the SDK and the runtime disagree. A player's connect whose profile does not read is one of these:
`on_connect` does not run for it, and a start leaves that player out of `ctx.players()`, saying so,
and reads the rest. A connect or a start's entry that carries no profile at all is said the same
way, but the line advises updating the `jamfox` command, whose older releases tell an actor nothing
of who a player is. A player left out of a start is not here as far as the instance knows until
they connect again: `send_all` skips them, a command of theirs still reaches `on_command` from an
id `ctx.players()` does not list, and `on_disconnect` can run for them. A panic's message and its place reach stderr too. Under
`jamfox serve` and `jamfox test` each line is printed with the actor's name
([Running it locally: The log](https://docs.jamfox.com/guides/running-locally/#the-log)).
