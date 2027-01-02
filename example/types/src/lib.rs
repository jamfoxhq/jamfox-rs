//! The example game's actor types, declared once for every actor crate of the game, the messages
//! its lobby and its tables send each other, and a table's commands, which the lobby's tests send
//! to a table. A message between actors is a type of its own, which no page can send.

use jamfox::Main;
use serde::{Deserialize, Serialize};

jamfox::actor_types! {
    // One lobby, `lobby.main`: a page that names another key reaches an actor that ends at once.
    pub Lobby = "lobby": ToLobby, key Main;
    // A table is numbered, which its key writes as the number's text: `table.7`.
    pub Table = "table": ToTable, key u32;
}

/// What a table tells the lobby.
#[derive(Serialize, Deserialize)]
pub enum ToLobby {
    /// The table is ending, so the lobby lists it no longer.
    Closed,
}

/// What a player tells a table.
#[derive(Serialize, Deserialize)]
pub enum TableCommand {
    /// Tells the lobby, and ends the table.
    Close,
}

/// What the lobby tells a table.
#[derive(Serialize, Deserialize)]
pub enum ToTable {
    /// A player opened the table from the lobby: their handle, which the table shows.
    Opened { by: String },
}
