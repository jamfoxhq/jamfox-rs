//! The test game's desk, `desk.<key>`: it takes or refuses what a player or the sender tells it,
//! or refuses after accepting, which crashes the quantum, and a desk whose key is `closed` declines
//! it, ending at once. It handles two events a commit, so that a burst of messages spans batches.

use std::time::Duration;

use answers_types::{Desk, DeskCommand, Taken, ToDesk};
use jamfox::Store;
use jamfox::{
    Actor, Ctx, Decline, Error, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Stub, Timer,
};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
struct DeskGame {
    labels: Vec<String>,
    parts: u32,
}

/// The store's collection that holds a row for each label taken.
const STORED: &str = "taken";

/// Takes `label`: into the state's list, and as a row of the store.
fn take(desk: &mut DeskGame, store: &mut Store, label: String) {
    store
        .set(STORED, &label, &true)
        .expect("a test's label is small");
    desk.labels.push(label);
}

/// The desk's list, as `List` sends it.
fn listed(desk: &DeskGame, store: &Store) -> Taken {
    let stored = store
        .list::<bool>(STORED, "")
        .map(|row| row.expect("the desk wrote each row").0)
        .collect();
    Taken {
        labels: desk.labels.clone(),
        parts: desk.parts,
        stored,
    }
}

impl Actor for DeskGame {
    type Command = DeskCommand;
    type Type = Desk;
    type Persistence = Snapshot;

    const EVENTS_PER_COMMIT: u32 = 2;

    fn start(_setup: &mut Setup, key: String) -> Result<Self, Error> {
        if key == "closed" {
            return Err(Decline::new("this desk is closed").into());
        }
        Ok(DeskGame::default())
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: DeskCommand,
    ) -> Result<(), Refusal> {
        match command {
            DeskCommand::Take { label } => {
                let (desk, ctx) = state.accept();
                take(desk, ctx.store_mut(), label);
            }
            DeskCommand::Refuse { why } => return Err(state.refuse(why)),
            DeskCommand::RefuseAtLength { chars } => return Err(state.refuse("x".repeat(chars))),
            DeskCommand::Arm { after_ms } => {
                let ctx = state.accept().1;
                let at = ctx.now() + Duration::from_millis(after_ms);
                ctx.set_timer("split", at);
            }
            DeskCommand::List => {
                let (desk, ctx) = state.accept();
                let taken = listed(desk, ctx.store());
                ctx.send(&player, taken).expect("a test's list is small");
            }
            DeskCommand::Late { label } => {
                let refusal = state.refuse("too late");
                let (desk, ctx) = state.accept();
                if let Some(label) = label {
                    take(desk, ctx.store_mut(), label);
                    let taken = listed(desk, ctx.store());
                    ctx.send(&player, taken).expect("a test's list is small");
                }
                return Err(refusal);
            }
        }
        Ok(())
    }

    fn on_message(state: Pending<'_, Self>, _from: Stub, message: ToDesk) -> Result<(), Refusal> {
        match message {
            ToDesk::Take { label } => {
                let (desk, ctx) = state.accept();
                take(desk, ctx.store_mut(), label);
            }
            ToDesk::Refuse { why } => return Err(state.refuse(why)),
            ToDesk::Late { label } => {
                let refusal = state.refuse("too late");
                let (desk, ctx) = state.accept();
                if let Some(label) = label {
                    take(desk, ctx.store_mut(), label);
                }
                return Err(refusal);
            }
        }
        Ok(())
    }

    // The firing commits part way once, between its two parts, so that what the batch answered
    // before it commits there and what it answers after commits at the batch's end.
    fn on_timer(&mut self, _ctx: &mut Ctx, _timer: Timer) -> Next {
        self.parts += 1;
        if self.parts % 2 == 1 {
            Next::Again
        } else {
            Next::Done
        }
    }
}

fn main() {
    jamfox::run::<DeskGame>()
}

#[cfg(test)]
mod tests {
    use answers_types::{DeskCommand, Taken};
    use jamfox::test::{Undelivered, World, allow_crashes};
    use serde::Serialize;

    /// A command the desk's `Command` has no variant for, as a page of another version might send.
    #[derive(Serialize)]
    enum Stale {
        Fly,
    }

    fn take(label: &str) -> DeskCommand {
        DeskCommand::Take {
            label: label.into(),
        }
    }

    #[test]
    fn a_refusal_is_the_answer_to_the_command_with_its_reason() {
        let world = World::new();
        let alice = world.player("alice").connect(&world.actor("desk", "main"));

        let refused = alice
            .send(&DeskCommand::Refuse { why: "no".into() })
            .expect("the desk ran the command");
        let taken = alice.send(&take("a")).expect("the desk ran the command");

        assert_eq!(refused.refusal::<String>().as_deref(), Some("no"));
        assert_eq!(taken.refusal::<String>(), None);
        // A refusal is the command's answer, not a message to the player.
        assert_eq!(alice.received(), []);
    }

    /// A command the game cannot read did not run, and says why; it crashes nothing, so the desk
    /// handles the next command as it would have.
    #[test]
    fn a_command_the_game_cannot_read_did_not_run_and_the_actor_goes_on() {
        let world = World::new();
        let alice = world.player("alice").connect(&world.actor("desk", "main"));

        let stale = alice.send(&Stale::Fly);
        alice.send(&take("a")).expect("the desk ran the command");
        alice
            .send(&DeskCommand::List)
            .expect("the desk ran the command");

        let sentence = "the game could not read this command: no handler for command Fly; this \
                        game takes Take, Refuse, RefuseAtLength, Arm, List, Late";
        assert_eq!(stale, Err(Undelivered::NotRun(sentence.to_owned())));
        let listed: Taken = alice.received()[0].read();
        assert_eq!(listed.labels, ["a"]);
    }

    /// A reason is at most 4 KiB as the SDK encodes it: one of exactly that is the answer, and one
    /// a byte longer is replaced by a sentence saying how long it was.
    #[test]
    fn a_reason_past_4_kib_is_replaced_by_a_sentence_saying_so() {
        let world = World::new();
        let alice = world.player("alice").connect(&world.actor("desk", "main"));
        // A string of 32 characters or more is written with a marker and a length of 3 bytes in all.
        let fits = 4096 - 3;

        let at_limit = alice
            .send(&DeskCommand::RefuseAtLength { chars: fits })
            .expect("the desk ran the command");
        let past = alice
            .send(&DeskCommand::RefuseAtLength { chars: fits + 1 })
            .expect("the desk ran the command");

        assert_eq!(at_limit.refusal::<String>(), Some("x".repeat(fits)));
        assert_eq!(
            past.refusal::<String>().as_deref(),
            Some("the reason this was refused for was 4097 bytes, too big to send")
        );
    }

    /// The answer is what the actor recorded, so a new instance, after an eviction, refuses and
    /// takes as the last one did, and what was refused before changed nothing it kept.
    #[test]
    fn a_new_instance_answers_as_the_last_did() {
        let world = World::new();
        let desk = world.actor("desk", "main");
        let alice = world.player("alice").connect(&desk);
        alice.send(&take("a")).expect("the desk ran the command");
        alice
            .send(&DeskCommand::Refuse { why: "no".into() })
            .expect("the desk ran the command");

        desk.evict();
        let refused = alice
            .send(&DeskCommand::Refuse {
                why: "still no".into(),
            })
            .expect("the desk ran the command");
        alice
            .send(&DeskCommand::List)
            .expect("the desk ran the command");

        assert_eq!(refused.refusal::<String>().as_deref(), Some("still no"));
        let listed: Taken = alice.received()[0].read();
        assert_eq!(listed.labels, ["a"]);
    }

    fn late(label: Option<&str>) -> DeskCommand {
        DeskCommand::Late {
            label: label.map(Into::into),
        }
    }

    /// A command refused after it was accepted crashes its quantum, whether or not the handler
    /// changed anything after accepting: the page's `send` fails as for a crash, never with the
    /// reason, and the state, the store and the players are as before the command, the message it
    /// sent never sent. The desk then goes on from its last commit.
    #[test]
    fn a_command_refused_after_it_was_accepted_crashes_and_changes_nothing() {
        let world = World::new();
        let alice = world.player("alice").connect(&world.actor("desk", "main"));
        alice.send(&take("a")).expect("the desk ran the command");

        let (sent, crashes) = allow_crashes(|| {
            [
                alice.send(&late(Some("b"))).map(|_| ()),
                alice.send(&late(None)).map(|_| ()),
            ]
        });
        alice
            .send(&DeskCommand::List)
            .expect("the desk ran the command");

        assert_eq!(sent, [Err(Undelivered::Failed), Err(Undelivered::Failed)]);
        assert_eq!(crashes.len(), 2, "{crashes:?}");
        assert!(
            crashes.iter().all(|c| c.actor.ends_with("desk.main")),
            "{crashes:?}"
        );
        let received = alice.received();
        assert_eq!(received.len(), 1, "the crash took back the list Late sent");
        let listed: Taken = received[0].read();
        assert_eq!(
            listed,
            Taken {
                labels: vec!["a".into()],
                parts: 0,
                stored: vec!["a".into()],
            }
        );
    }
}
