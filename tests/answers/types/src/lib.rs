//! The test game's actor types, what the sender sends the desk, and both actors' commands, which
//! the tests send.

use jamfox::Main;
use serde::{Deserialize, Serialize};

jamfox::actor_types! {
    // A desk whose key is "closed" declines it, and so ends at once.
    pub Desk = "desk": ToDesk, key String;
    pub Sender = "sender": jamfox::Nothing, key Main;
}

/// What the sender sends a desk.
#[derive(Serialize, Deserialize)]
pub enum ToDesk {
    /// Taken, and kept in the desk's list.
    Take { label: String },
    /// Refused, for `why`.
    Refuse { why: String },
    /// Accepted, then refused with a refusal made before accepting: taken as `Take` would be, when
    /// there is a label, and then the quantum crashes, so the desk keeps nothing of it.
    Late { label: Option<String> },
}

/// What a player tells a desk.
#[derive(Serialize, Deserialize)]
pub enum DeskCommand {
    /// Taken, and kept in the desk's list.
    Take { label: String },
    /// Refused, for `why`.
    Refuse { why: String },
    /// Refused, for a string of `chars` characters.
    RefuseAtLength { chars: usize },
    /// Sets a timer `after_ms` from now, whose firing commits part way once before it is done.
    Arm { after_ms: u64 },
    /// Sends the player the desk's list.
    List,
    /// As [`ToDesk::Late`], from a player, who is also sent the desk's list when there is a label,
    /// which the crash takes back.
    Late { label: Option<String> },
}

/// The desk's list, in the order it took what it took.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Taken {
    pub labels: Vec<String>,
    /// How many parts of the timer's firing have run.
    pub parts: u32,
    /// The labels the desk's store holds a row for, sorted: one is written beside each label taken.
    pub stored: Vec<String>,
}

/// What a player tells the sender.
#[derive(Serialize, Deserialize)]
pub enum SenderCommand {
    /// Sends the desk of that key, in one quantum: take "a", refuse "b", a message the desk cannot
    /// read, take "c", refuse "d".
    Burst { desk: String },
    /// Sends the desk of that key, in one quantum: take "a", a `Late` labelled "b", take "c".
    Late { desk: String },
}

/// What the sender tells everyone when one of its messages did not run.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Heard {
    pub to: String,
    pub kind: String,
    pub why: String,
}
