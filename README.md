# The Jamfox Rust SDK

The `jamfox` crate is the SDK that a [Jamfox](https://docs.jamfox.com) game's actors are written
with. Each actor type is a binary crate, built for `wasm32-wasip1`, whose type implements the
`Actor` trait, with a handler for each event the runtime hands it, and whose `main` hands that type
to `jamfox::run`.

## Installing it

A game depends on it by git address, pinned to a release's tag:

```toml
[dependencies]
jamfox = { git = "https://github.com/jamfoxhq/jamfox-rs", tag = "v0.4.0" }
serde = { version = "1", features = ["derive"] }
```

## An example

A counter that every player shares: a player sends `Increment`, and everyone is told the new value.

```rust
use jamfox::{Actor, Ctx, Error, Main, Pending, Player, PlayerId, Refusal, Setup, Snapshot};
use serde::{Deserialize, Serialize};

// The actor type "counter", with one actor, counter.main. Other actors send it nothing.
jamfox::actor_types! { Counter = "counter": jamfox::Nothing, key Main; }

/// What a page may send: `counter.send("Increment", {})`.
#[derive(Deserialize)]
enum Command {
    Increment,
}

/// What every page is sent.
#[derive(Serialize)]
struct Value {
    value: u64,
}

/// The state, which the SDK saves after every change, since its persistence is Snapshot.
#[derive(Default, Serialize, Deserialize)]
struct Count {
    value: u64,
}

impl Actor for Count {
    type Command = Command;
    type Type = Counter;
    type Persistence = Snapshot;

    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(Count::default())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        ctx.send(&player.id, Value { value: self.value })
            .expect("a number is never too big to send");
    }

    fn on_command(
        state: Pending<'_, Self>,
        _player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        match command {
            Command::Increment => {
                let (count, ctx) = state.accept();
                count.value += 1;
                ctx.send_all(Value { value: count.value })
                    .expect("a number is never too big to send");
            }
        }
        Ok(())
    }
}

fn main() {
    jamfox::run::<Count>()
}
```

[`example/`](example) is a whole game to read: a lobby that opens numbered tables, which message
each other, with their tests.

## Documentation

- The reference, at [docs.jamfox.com/rust/](https://docs.jamfox.com/rust/), documents the whole
  API, with samples compiled against each release. Start with
  [The Actor trait](https://docs.jamfox.com/rust/actor/),
  [State and the store](https://docs.jamfox.com/rust/state/) and
  [Testing](https://docs.jamfox.com/rust/testing/). Its sources are in [`docs/`](docs).
- The guide, at [docs.jamfox.com](https://docs.jamfox.com), says how the platform behaves: worlds,
  players and pages, state, time, limits, and how to build, test and deploy a game.

## Development

`./ci.sh` runs every check that CI runs: formatting, clippy, the docs, the tests natively and in
the sandbox, the example's tests, the reference's build and the documentation's links. It takes
`jamfox` from `PATH`, the release [`.jamfox-cli`](.jamfox-cli) names, and builds with the Rust that
it ships; the reference's build needs Node 24 and npm too. A release is made by the `tag` workflow,
which tags the version `Cargo.toml` names and attaches the built reference to the tag's release.

## Licence

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT licence](LICENSE-MIT), at your option.
