---
title: API index
description: Every public item of the jamfox crate, jamfox::bytes, jamfox::key and jamfox::test, with a line each and a link to the page that explains it, to look up a name.
---

Every public item of the crate, by name. Methods are listed under their type. `cargo doc --open`,
run in a game's workspace, documents every item too, from the crate's own doc comments.

## jamfox

| Item                         | What it is                                                                 | Explained in |
| ---------------------------- | -------------------------------------------------------------------------- | ------------ |
| `Actor`                      | the trait an actor type implements                                         | [The Actor trait](/actor/) |
| `Actor::Command`             | what pages may send                                                        | [Commands](/commands/#the-command-enum) |
| `Actor::Type`                | the actor type as `actor_types!` declares it                               | [Actor types](/actor-types/) |
| `Actor::Persistence`         | `Snapshot` or `Manual`                                                     | [State](/state/) |
| `Actor::EVENTS_PER_COMMIT`   | how many events one quantum takes at most                                  | [The Actor trait](/actor/#associated-types-and-the-constant) |
| `Actor::start`               | makes a new state                                                          | [The Actor trait](/actor/#start) |
| `Actor::resume`              | readies every new instance                                                 | [The Actor trait](/actor/#resume) |
| `Actor::on_command`          | a player's command                                                         | [Commands](/commands/#pending) |
| `Actor::on_message`          | another actor's message                                                    | [Messages](/messages/#receiving) |
| `Actor::on_unhandled`        | a message this actor sent did not run                                      | [Messages](/messages/#when-a-message-does-not-run) |
| `Actor::on_connect`          | a player arrived                                                           | [The Actor trait](/actor/#on_connect-and-on_disconnect) |
| `Actor::on_disconnect`       | a player left                                                              | [The Actor trait](/actor/#on_connect-and-on_disconnect) |
| `Actor::on_timer`            | a timer came due                                                           | [Timers](/timers/#a-firing) |
| `Actor::on_profile`          | the platform's answer about a player                                       | [Asking the platform](/platform/) |
| `run`                        | runs an actor type; `main` calls it                                        | [The Actor trait](/actor/#jamfoxrun) |
| `Error`                      | what `start` and `resume` fail with                                        | [The Actor trait](/actor/#error) |
| `Ctx`                        | what a handler acts with                                                   | [Ctx and Setup](/ctx/) |
| `Ctx::now`                   | the quantum's instant                                                      | [The clock](/clock-and-randomness/#the-clock) |
| `Ctx::event_time`            | the instant stamped on the event                                           | [The clock](/clock-and-randomness/#the-clock) |
| `Ctx::players`               | everyone connected                                                         | [Players](/players/#who-is-here) |
| `Ctx::send`                  | sends a player a message                                                   | [Players](/players/#sending-to-players) |
| `Ctx::send_all`              | sends everyone connected a message                                         | [Players](/players/#sending-to-players) |
| `Ctx::send_to`               | sends another actor a message                                              | [Messages](/messages/#sending) |
| `Ctx::send_to_with`          | sends another actor a message with a meta                                  | [Messages](/messages/#sending) |
| `Ctx::ask_profile`           | asks the platform who a player is                                          | [Asking the platform](/platform/#asking) |
| `Ctx::set_timer`             | sets or moves a timer                                                      | [Timers](/timers/#setting-and-cancelling) |
| `Ctx::cancel_timer`          | takes a timer down, and stops it repeating                                 | [Timers](/timers/#setting-and-cancelling) |
| `Ctx::set_repeating_timer`   | makes a timer fire every period until cancelled                            | [Timers](/timers/#repeating) |
| `Ctx::timer`                 | the instant a timer stands at                                              | [Timers](/timers/#reading-timers) |
| `Ctx::timers`                | every timer that stands                                                    | [Timers](/timers/#reading-timers) |
| `Ctx::store`, `store_mut`    | the actor's store                                                          | [State](/state/#the-store) |
| `Ctx::end`                   | ends the actor at the commit                                               | [Ending an actor](/ending/#ctxend) |
| `Setup`                      | the `Ctx` of `start` and `resume`, which cannot send or ask                | [Ctx and Setup](/ctx/#why-setup-cannot-send) |
| `Starting`, `Handling`       | `Ctx`'s parameter: whose `Ctx` it is                                       | [Ctx and Setup](/ctx/#the-types) |
| `Pending`                    | a command or message not yet accepted                                      | [Commands](/commands/#pending) |
| `Pending::ctx`               | reads the `Ctx` before accepting                                           | [Commands](/commands/#pending) |
| `Pending::accept`            | takes the command; gives the state and `Ctx` to change                     | [Commands](/commands/#pending) |
| `Pending::refuse`            | refuses with a reason                                                      | [Commands](/commands/#refusals) |
| `Pending::check`             | hands back an `Ok`'s value or refuses with an `Err`'s reason, for `?`      | [Commands](/commands/#pending) |
| `Refusal`                    | a refused command or message, returned as `Err`                            | [Errors](/errors/#refusal) |
| `within`                     | whether a value lies in a range, as a refusal's reason                     | [Commands](/commands/#within) |
| `PlayerId`                   | a player's id                                                              | [Players](/players/#playerid) |
| `PlayerId::as_str`           | the id's text                                                              | [Players](/players/#playerid) |
| `Profile`                    | what the platform says about a player: `handle`                            | [Asking the platform](/platform/#profile) |
| `ProfileError`               | why there is no profile: `NotFound`, `Unavailable`                         | [Asking the platform](/platform/#profileerror) |
| `Snapshot`                   | the SDK saves the whole state                                              | [State](/state/#snapshot) |
| `Manual`                     | the actor writes its own rows                                              | [State](/state/#manual) |
| `Persistence`                | the sealed trait of `Snapshot` and `Manual`                                | [State](/state/) |
| `Store`                      | the actor's key/value store                                                | [State](/state/#the-store) |
| `Store::get`                 | reads a row                                                                | [State](/state/#the-store) |
| `Store::list`                | walks a collection's rows under a prefix                                   | [State](/state/#the-store) |
| `Store::set`                 | writes a row                                                               | [State](/state/#when-the-store-refuses) |
| `Store::delete`              | removes a row                                                              | [State](/state/#the-store) |
| `Store::delete_prefix`       | removes every row under a prefix                                           | [State](/state/#the-store) |
| `Timer`                      | a firing: `name` and `at`                                                  | [Timers](/timers/#a-firing) |
| `Timer::repeat`              | sets the timer again once, keeping its phase                               | [Timers](/timers/#repeating-by-hand) |
| `Next`                       | what `on_timer` returns: `Done` or `Again`                                 | [Timers](/timers/#work-in-parts) |
| `actor_types!`               | declares a game's actor types                                              | [Actor types](/actor-types/#actor_types) |
| `ActorType`                  | the sealed trait `actor_types!` implements: `NAME`, `Message`, `Key`, `encode`, `decode` | [Actor types](/actor-types/#the-actortype-trait) |
| `Stub`                       | the address of another actor                                               | [Messages](/messages/#stub) |
| `Stub::new`                  | the stub to a key, as `RustName::new` makes it                             | [Actor types](/actor-types/#making-a-stub-to-a-key) |
| `Stub::actor_type`, `key_text`, `name`, `untyped`, `key` | read a stub                                    | [Messages](/messages/#stub) |
| `Stub::is`, `Stub::cast`     | whether an untyped stub is of a type, and it as that type                  | [Messages](/messages/#stub) |
| `AnyType`                    | the type of an untyped `Stub`                                              | [Messages](/messages/#stub) |
| `Nothing`                    | the `Message` of a type that takes none                                    | [Messages](/messages/#receiving) |
| `Unhandled`                  | why a message did not run: refused, not run, or never delivered            | [Messages](/messages/#when-a-message-does-not-run) |
| `Reason`                     | the receiver's reason for a refusal: `read`, `as_bytes`                    | [Messages](/messages/#when-a-message-does-not-run) |
| `Misuse`                     | a call the game made that was refused                                      | [Errors](/errors/#misuse) |
| `Decline`                    | declines a key in `start`: `new`, `reason`                                 | [Ending an actor](/ending/#declining-a-key) |
| `Main`                       | the one key of a type with one actor, `main`                               | [Actor types](/actor-types/#keys) |
| `unique_key`                 | a random 22-character key                                                  | [Actor types](/actor-types/#unique_key) |
| `random`                     | fills bytes with randomness                                                | [Randomness](/clock-and-randomness/#randomness) |
| `KIND_LIMIT`                 | 256: the longest kind of a message, in bytes                               | [Players](/players/#sending-to-players) |
| `PAYLOAD_LIMIT`              | 65,536: the largest payload of a message, in bytes                         | [Players](/players/#sending-to-players) |
| `META_LIMIT`                 | 256: the longest meta of a message to an actor, in bytes                   | [Messages](/messages/#sending) |

## jamfox::bytes

| Item          | What it is                                                         | Explained in |
| ------------- | ------------------------------------------------------------------ | ------------ |
| `serialize`, `deserialize` | a field written as bytes: `#[serde(with = "jamfox::bytes")]` | [Commands](/commands/#bytes) |

## jamfox::key

| Item          | What it is                                                         | Explained in |
| ------------- | ------------------------------------------------------------------ | ------------ |
| `Key`         | a value written as its own text: `to_key`, `from_key`              | [Actor types](/actor-types/#keys) |
| `Main`        | the same as `jamfox::Main`                                         | [Actor types](/actor-types/#keys) |
| `unique_key`  | the same as `jamfox::unique_key`                                   | [Actor types](/actor-types/#unique_key) |
| `is_key`      | whether text is a key on the wire                                  | [Actor types](/actor-types/#keys) |
| `Encoding`    | the sealed trait of the two ways a key is written                  | [Actor types](/actor-types/#keys) |
| `Text`, `Json` | the two ways: as text, and as base64url of JSON                   | [Actor types](/actor-types/#keys) |

## jamfox::test

| Item                    | What it is                                                     | Explained in |
| ----------------------- | -------------------------------------------------------------- | ------------ |
| `World`                 | a world of the game's actors: `new`, `actor`                   | [Testing](/testing/#world) |
| `WorldActor`            | one actor of a world: `connect`, `try_connect`, `evict`        | [Testing](/testing/#worldactor) |
| `Player`                | a connected player: `send`, `received`, `disconnect`           | [Testing](/testing/#player) |
| `Message`               | a message a player received: `kind`, `payload`, `read`         | [Testing](/testing/#message-and-replies) |
| `Replies`               | what the actor answered a command it ran: `refusal`            | [Testing](/testing/#message-and-replies) |
| `Undelivered`           | why a command did not run or never got through                 | [Testing](/testing/#undelivered) |
| `advance`               | moves the test's clock                                         | [Testing](/testing/#the-clock) |
| `allow_crashes`         | runs calls in which a crash fails nothing                      | [Testing](/testing/#expecting-a-crash) |
| `Crash`                 | a crash inside `allow_crashes`: `actor`, `reason`              | [Testing](/testing/#expecting-a-crash) |
| `requests`              | what the actors asked the platform                             | [Testing](/testing/#answering-the-platform) |
| `reply`                 | answers a request                                              | [Testing](/testing/#answering-the-platform) |
| `Request`               | a request: `actor`, `service`, `kind`, `payload`, `player`     | [Testing](/testing/#answering-the-platform) |
| `Reply`                 | an answer: `found`, `not_found`, `unavailable`, `new`          | [Testing](/testing/#answering-the-platform) |
| `profile`               | a player's profile, for `Reply::found`                         | [Testing](/testing/#answering-the-platform) |
| `store`                 | a store of the test's own                                      | [Testing](/testing/#store-assets-and-encoded_size) |
| `assets`                | mounts an actor type's assets                                  | [Testing](/testing/#store-assets-and-encoded_size) |
| `encoded_size`          | how many bytes a value takes in the store                      | [Testing](/testing/#store-assets-and-encoded_size) |
