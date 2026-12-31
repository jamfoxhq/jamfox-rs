//! The example's table, `table.<number>`: the lobby tells it who opened it, by their handle, and
//! it tells whoever connects its number and who that was. A player's `Close` tells the lobby and ends the
//! table, which closes every page's stub to it for good; whatever reaches its key after that makes
//! a fresh table, which nobody has opened.

use jamfox::{Actor, Ctx, Error, Main, Pending, Player, PlayerId, Refusal, Setup, Snapshot, Stub};
use serde::{Deserialize, Serialize};
use tables_types::{Lobby, Table, TableCommand as Command, ToLobby, ToTable};

/// Sent to each player who connects, and to everyone once the lobby says who opened the table.
#[derive(Serialize)]
struct Welcome<'a> {
    key: u32,
    opened_by: Option<&'a str>,
}

#[derive(Serialize, Deserialize)]
struct TableGame {
    key: u32,
    /// The handle of whoever opened it, as the lobby said it.
    opened_by: Option<String>,
}

impl TableGame {
    fn welcome(&self) -> Welcome<'_> {
        Welcome {
            key: self.key,
            opened_by: self.opened_by.as_deref(),
        }
    }
}

impl Actor for TableGame {
    type Command = Command;
    type Type = Table;
    type Persistence = Snapshot;

    // The key is all a table is made with; who opened it comes in the lobby's message, which a
    // page that reaches the table first has not seen yet.
    fn start(_setup: &mut Setup, key: u32) -> Result<Self, Error> {
        Ok(TableGame {
            key,
            opened_by: None,
        })
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        ctx.send(&player.id, self.welcome())
            .expect("a table's number and a handle are well within a message's limits");
    }

    fn on_command(
        state: Pending<'_, Self>,
        _player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        match command {
            Command::Close => {
                let (_, ctx) = state.accept();
                let lobby = Lobby::new(Main).expect("main is a key");
                ctx.send_to(&lobby, ToLobby::Closed).expect(
                    "a table's number and a player's id are well within a message's limits",
                );
                ctx.end();
                Ok(())
            }
        }
    }

    fn on_message(state: Pending<'_, Self>, from: Stub, message: ToTable) -> Result<(), Refusal> {
        if !from.is::<Lobby>() {
            return Err(state.refuse("only the lobby opens a table"));
        }
        match message {
            ToTable::Opened { by } => {
                let (table, ctx) = state.accept();
                table.opened_by = Some(by);
                ctx.send_all(table.welcome())
                    .expect("a table's number and a handle are well within a message's limits");
                Ok(())
            }
        }
    }
}

fn main() {
    jamfox::run::<TableGame>()
}
