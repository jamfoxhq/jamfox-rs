---
title: Asking the platform
description: Asking who a player is with ctx.ask_profile, the answer in on_profile, Profile and its handle, ProfileError, keeping handles in state, and answering the request in a test.
---

An actor can ask the platform one thing: who a player is. The answer arrives later, as an event of
its own ([Players and pages: What an actor knows](https://docs.jamfox.com/concepts/players-and-pages/#what-an-actor-knows-about-a-player)).

## Asking

```rust ignore
pub fn ask_profile(&mut self, player: &PlayerId);

fn on_profile(&mut self, ctx: &mut Ctx, player: PlayerId, profile: Result<Profile, ProfileError>);
```

`ctx.ask_profile(&player)` asks; it is on the handlers' `Ctx` alone, not on `Setup`. The answer
reaches `on_profile`, about `player`, on whichever instance is running when it arrives, whenever
the platform gives it. `ctx.event_time()` there is when the answer was queued for the actor.

An answer still owed when the actor moves or its server restarts is lost, and so is one whose
`on_profile` crashes alone, so a game that needs it asks again. A game that asks in a loop is
bounded: past 256 questions waiting, a question is answered unavailable at once, and past 1,024
waiting it is dropped ([Limits: An actor's work](https://docs.jamfox.com/concepts/limits/#an-actors-work)).

## Profile

```rust ignore
#[non_exhaustive]
pub struct Profile {
    pub handle: String,
}
```

`handle` is the player's public name on Jamfox: 1 to 40 bytes of `a-z`, `0-9` and `-`, the first a
letter or a digit. A game may rely on that shape, for instance to know a row holding a handle
always fits. A player may change their handle, and nothing tells the actor, so ask on each
connection. `Profile` is `#[non_exhaustive]`: the platform may send members this build does not
know, which are ignored, and a game reads a `Profile` but never makes one. A test makes one with
`jamfox::test::profile(handle)` ([In tests](#in-tests)). It serializes as the platform's document,
a map of its fields by name.

Under `jamfox serve`, a player's handle is their id unless `--profiles` names another
([Running it locally: Handles](https://docs.jamfox.com/guides/running-locally/#handles)).

## ProfileError

| Variant               | Meaning                                                                                       |
| --------------------- | --------------------------------------------------------------------------------------------- |
| `NotFound`            | the platform has no such player; asking again will not change it                              |
| `Unavailable(String)` | the platform could not answer now, for the reason given; asking again later may work          |

`Unavailable` covers a platform that failed or timed out, a runtime that serves no profiles, an
actor with as many questions waiting as it may have, and an answer that could not be read.
`ProfileError` is `#[non_exhaustive]`, so a `match` needs an arm for the rest. Its `Display` is a
sentence: `the platform has no such player`, or `the platform could not answer: <reason>`.

## Keeping handles in state

Ask as each player arrives, keep the answer, and send the names with the views:

```rust no_run
use std::collections::BTreeMap;

use jamfox::{
    Actor, Ctx, Error, Main, Pending, PlayerId, Profile, ProfileError, Refusal, Setup, Snapshot,
};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Room = "room": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {}

/// Everyone's name, as each page shows it.
#[derive(Serialize)]
struct Names<'a> {
    names: &'a BTreeMap<PlayerId, String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Lounge {
    names: BTreeMap<PlayerId, String>,
}

impl Lounge {
    fn send_names(&self, ctx: &mut Ctx) {
        if let Err(misuse) = ctx.send_all(Names { names: &self.names }) {
            eprintln!("the names were not sent: {misuse}");
        }
    }
}

impl Actor for Lounge {
    type Command = Command;
    type Type = Room;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Lounge::default())
    }

    fn on_command(_: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {}
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: PlayerId) {
        // Until the answer comes, the page shows the id.
        self.names.entry(player.clone()).or_insert_with(|| player.to_string());
        ctx.ask_profile(&player);
        self.send_names(ctx);
    }

    fn on_disconnect(&mut self, ctx: &mut Ctx, player: PlayerId) {
        self.names.remove(&player);
        self.send_names(ctx);
    }

    fn on_profile(
        &mut self,
        ctx: &mut Ctx,
        player: PlayerId,
        profile: Result<Profile, ProfileError>,
    ) {
        // An answer for a player who has left since is of no use.
        if !ctx.players().contains(&player) {
            return;
        }
        match profile {
            Ok(profile) => {
                self.names.insert(player, profile.handle);
                self.send_names(ctx);
            }
            Err(why) => eprintln!("no handle for {player}: {why}"),
        }
    }
}

fn main() {
    jamfox::run::<Lounge>()
}
```

The names map grows with the players, so this `Snapshot` suits a room of tens of players, not
thousands: past 4 KiB its save crashes ([State and the store](/state/#snapshot)).

## In tests

A test is the platform: the question waits in `jamfox::test::requests()` until the test answers it
with `jamfox::test::reply`, such as `reply(&request, Reply::found(&profile("ada")))`
([Testing: Answering the platform](/testing/#answering-the-platform)).
