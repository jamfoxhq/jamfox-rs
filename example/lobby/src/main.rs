//! The example's lobby, `lobby.main`: a player's `Open` names a table by its number, and the lobby
//! tells that table who opened it, by the handle the player connected with, which makes it if
//! nothing has, and lists the open tables to everyone. An `Open` from a player the lobby has not
//! been told is here is refused, since it has no handle to give. A table that closes tells the lobby, which lists it no longer. Nothing lists a world's
//! actors, so this list is the only one there is.

use std::collections::BTreeSet;

use jamfox::{
    Actor, Ctx, Error, Main, Pending, Player, PlayerId, Refusal, Setup, Snapshot, Stub, Unhandled,
};
use serde::{Deserialize, Serialize};
use tables_types::{Lobby, Table, ToLobby, ToTable};

// Serialize too, so that a test sends a command as the game takes it (jamfox::test).
#[derive(Serialize, Deserialize)]
enum Command {
    Open { table: u32 },
}

/// The open tables, by number, as everyone is told each time the list changes and as each player
/// who connects is told.
#[derive(Serialize, Deserialize)]
struct Tables {
    tables: Vec<u32>,
}

#[derive(Default, Serialize, Deserialize)]
struct LobbyGame {
    tables: BTreeSet<u32>,
}

impl LobbyGame {
    fn listed(&self) -> Tables {
        Tables {
            tables: self.tables.iter().copied().collect(),
        }
    }

    /// Tells `to`, or everyone when it is none, the open tables. The list grows with the tables, so
    /// it could in principle outgrow a message, though a world holds far fewer actors than that: a
    /// list too big to send is not sent, and the line on stderr says why, rather than the lobby
    /// crashing and taking the command that opened a table with it.
    fn list(&self, ctx: &mut Ctx, to: Option<&PlayerId>) {
        let sent = match to {
            Some(player) => ctx.send(player, self.listed()),
            None => ctx.send_all(self.listed()),
        };
        if let Err(misuse) = sent {
            eprintln!("the tables were not listed: {misuse}");
        }
    }
}

impl Actor for LobbyGame {
    type Command = Command;
    type Type = Lobby;
    type Persistence = Snapshot;

    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(LobbyGame::default())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        self.list(ctx, Some(&player.id));
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        match command {
            Command::Open { table } => {
                // The table says who opened it by handle, so a sender the lobby has not been told
                // is here, and so has no handle for, opens nothing.
                let Some(here) = state.ctx().player(&player) else {
                    return Err(state.refuse("the lobby does not know you are here yet"));
                };
                let by = here.profile.handle.clone();
                let (lobby, ctx) = state.accept();
                let to = Table::new(table).expect("a number is always a key");
                ctx.send_to(&to, ToTable::Opened { by })
                    .expect("a table's number and a handle are well within a message's limits");
                lobby.tables.insert(table);
                lobby.list(ctx, None);
                Ok(())
            }
        }
    }

    fn on_message(state: Pending<'_, Self>, from: Stub, message: ToLobby) -> Result<(), Refusal> {
        let Some(table) = from.cast::<Table>() else {
            return Err(state.refuse("only a table tells the lobby anything"));
        };
        match message {
            ToLobby::Closed => {
                let (lobby, ctx) = state.accept();
                lobby.tables.remove(&table.key());
                lobby.list(ctx, None);
                Ok(())
            }
        }
    }

    // A table that could not be told it was opened, its world holding as many actors as it may,
    // say, is not open.
    fn on_unhandled(&mut self, ctx: &mut Ctx, to: Stub, _kind: &str, _meta: &[u8], why: Unhandled) {
        eprintln!("{to} was not told it was opened: {why}");
        if let Some(table) = to.cast::<Table>()
            && self.tables.remove(&table.key())
        {
            self.list(ctx, None);
        }
    }
}

fn main() {
    jamfox::run::<LobbyGame>()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jamfox::test::{Undelivered, World, profile};
    use serde_json::{Value, json};

    use tables_types::TableCommand;

    use super::Command;

    fn tables(listed: &[u32]) -> Value {
        json!({ "tables": listed })
    }

    #[test]
    fn a_table_opened_from_the_lobby_is_listed_until_it_closes_and_its_key_then_makes_a_fresh_one()
    {
        let world = World::new();
        let lobby = world.actor("lobby", "main");
        let alice = world.player("alice").connect(&lobby);
        alice
            .send(&Command::Open { table: 7 })
            .expect("the lobby takes it");
        // A message between actors is handed over once the clock has moved on from when it was
        // sent.
        jamfox::test::advance(Duration::from_millis(1));
        let table = world.actor("table", "7");
        let bob = world.player("bob").connect(&table);
        let opened = bob.received();
        bob.send(&TableCommand::Close).expect("the table takes it");
        let after_close = bob.send(&TableCommand::Close);
        jamfox::test::advance(Duration::from_millis(1));
        // Carol waits for the key's next life, made once the table that ended has gone, which it
        // tries again a moment after the lobby has handled its Closed; and that life knows nothing
        // of who opened the last.
        let carol = world.player("carol").connect(&table);
        jamfox::test::advance(Duration::from_secs(1));

        let heard: Vec<Value> = alice
            .received()
            .iter()
            .filter(|message| message.kind() == "Tables")
            .map(|message| message.read::<Value>())
            .collect();
        assert_eq!(heard, [tables(&[]), tables(&[7]), tables(&[])]);
        let welcome = opened
            .iter()
            .find(|message| message.kind() == "Welcome")
            .expect("bob is welcomed");
        assert_eq!(
            welcome.read::<Value>(),
            json!({ "key": 7, "opened_by": "alice" })
        );
        assert!(
            matches!(after_close, Err(Undelivered::Ended)),
            "{after_close:?}"
        );
        let welcome = carol
            .received()
            .into_iter()
            .find(|message| message.kind() == "Welcome")
            .expect("carol is welcomed");
        assert_eq!(
            welcome.read::<Value>(),
            json!({ "key": 7, "opened_by": null })
        );
    }

    /// The table says who opened it by the handle they connected to the lobby with, not by
    /// their id.
    #[test]
    fn a_table_says_who_opened_it_by_their_handle() {
        let world = World::new();
        let alice = world
            .player_as("alice", &profile("ada-l"))
            .connect(&world.actor("lobby", "main"));
        alice
            .send(&Command::Open { table: 3 })
            .expect("the lobby takes it");
        jamfox::test::advance(Duration::from_millis(1));
        let bob = world.player("bob").connect(&world.actor("table", "3"));

        let welcome = bob
            .received()
            .into_iter()
            .find(|message| message.kind() == "Welcome")
            .expect("bob is welcomed");
        assert_eq!(
            welcome.read::<Value>(),
            json!({ "key": 3, "opened_by": "ada-l" })
        );
    }

    /// A key the table's type does not write, `007` for the table it writes as `7`, names no table
    /// it could ever make: the actor ends in its start, and a player's command to it is never run.
    #[test]
    fn a_key_its_type_does_not_write_ends_its_actor_at_once() {
        let world = World::new();
        let dan = world.player("dan").connect(&world.actor("table", "007"));
        let sent = dan.send(&TableCommand::Close);

        assert!(matches!(sent, Err(Undelivered::Ended)), "{sent:?}");
    }

    /// The lobby's key type is `Main`, so `lobby.main` is the only lobby: another key ends its
    /// actor at once, as any key its type does not write does.
    #[test]
    fn a_lobby_but_main_ends_at_once() {
        let world = World::new();
        let dan = world.player("dan").connect(&world.actor("lobby", "x"));
        let sent = dan.send(&Command::Open { table: 7 });

        assert!(matches!(sent, Err(Undelivered::Ended)), "{sent:?}");
    }
}
