//! The test game's sender, `sender.main`: a player's `Burst` sends a desk five messages in one
//! quantum, one of them a kind the desk cannot read, and `Late` three, one of which the desk
//! refuses after accepting; whatever of them did not run, the sender tells everyone of.

use answers_types::{Desk, Heard, Sender, SenderCommand, ToDesk};
use jamfox::{
    Actor, Ctx, Error, Main, Pending, PlayerId, Refusal, Setup, Snapshot, Stub, Unhandled,
};
use serde::{Deserialize, Serialize};

/// What a desk of an older build might have been sent: `Fly`, which the desk's `ToDesk` has no
/// variant for.
#[derive(Serialize, Deserialize)]
enum ToOldDesk {
    Fly,
}

jamfox::actor_types! { OldDesk = "desk": ToOldDesk, key String; }

#[derive(Default, Serialize, Deserialize)]
struct SenderGame;

impl Actor for SenderGame {
    type Command = SenderCommand;
    type Type = Sender;
    type Persistence = Snapshot;

    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(SenderGame)
    }

    fn on_command(
        state: Pending<'_, Self>,
        _player: PlayerId,
        command: SenderCommand,
    ) -> Result<(), Refusal> {
        match command {
            SenderCommand::Burst { desk } => {
                let ctx = state.accept().1;
                let to = Desk::new(desk.clone()).expect("a test names a desk's key");
                let old = OldDesk::new(desk).expect("a test names a desk's key");
                let take = |label: &str| ToDesk::Take {
                    label: label.into(),
                };
                let refuse = |why: &str| ToDesk::Refuse { why: why.into() };
                let sent = [
                    ctx.send_to(&to, take("a")),
                    ctx.send_to(&to, refuse("b")),
                    ctx.send_to(&old, ToOldDesk::Fly),
                    ctx.send_to(&to, take("c")),
                    ctx.send_to(&to, refuse("d")),
                ];
                for result in sent {
                    result.expect("each message is small");
                }
            }
            SenderCommand::Late { desk } => {
                let ctx = state.accept().1;
                let to = Desk::new(desk).expect("a test names a desk's key");
                let sent = [
                    ctx.send_to(&to, ToDesk::Take { label: "a".into() }),
                    ctx.send_to(
                        &to,
                        ToDesk::Late {
                            label: Some("b".into()),
                        },
                    ),
                    ctx.send_to(&to, ToDesk::Take { label: "c".into() }),
                ];
                for result in sent {
                    result.expect("each message is small");
                }
            }
        }
        Ok(())
    }

    fn on_unhandled(&mut self, ctx: &mut Ctx, to: Stub, kind: &str, _meta: &[u8], why: Unhandled) {
        let why = match why {
            Unhandled::Refused(reason) => {
                format!("refused: {}", reason.read::<String>().unwrap_or_else(|e| e))
            }
            Unhandled::NotRun(sentence) => format!("not run: {sentence}"),
            other => other.to_string(),
        };
        let heard = Heard {
            to: to.to_string(),
            kind: kind.to_owned(),
            why,
        };
        ctx.send_all(heard).expect("a notice's words are small");
    }
}

fn main() {
    jamfox::run::<SenderGame>()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use answers_types::{DeskCommand, Heard, SenderCommand, Taken};
    use jamfox::test::{Connection, World, allow_crashes};

    /// What `player` heard from the sender, in order.
    fn heard(player: &Connection) -> Vec<Heard> {
        player
            .received()
            .iter()
            .filter(|message| message.kind() == "Heard")
            .map(|message| message.read())
            .collect()
    }

    fn of(to: &str, kind: &str, why: &str) -> Heard {
        Heard {
            to: to.to_owned(),
            kind: kind.to_owned(),
            why: why.to_owned(),
        }
    }

    /// Five messages sent in one quantum reach the desk together, two to a commit, with a timer's
    /// firing that commits part way among them: each is answered at its own place, so the sender
    /// hears of the two the desk refused, with their reasons, and of the one it could not read,
    /// with its sentence, and the desk kept the two it took.
    #[test]
    fn each_message_of_a_burst_is_answered_at_its_place_and_the_sender_hears_why() {
        let world = World::new();
        let alice = world.player("alice").connect(&world.actor("desk", "main"));
        let bob = world.player("bob").connect(&world.actor("sender", "main"));
        // A timer set for now fires at the clock's next instant, which is when the burst sent now
        // is handed over.
        alice
            .send(&DeskCommand::Arm { after_ms: 0 })
            .expect("the desk ran the command");
        bob.send(&SenderCommand::Burst {
            desk: "main".into(),
        })
        .expect("the sender ran the command");
        jamfox::test::advance(Duration::from_millis(10));
        alice
            .send(&DeskCommand::List)
            .expect("the desk ran the command");

        assert_eq!(
            heard(&bob),
            [
                of("actor/desk.main", "Refuse", "refused: b"),
                of(
                    "actor/desk.main",
                    "Fly",
                    "not run: the game could not read this message: no handler for message Fly; \
                     this game takes Take, Refuse, Late",
                ),
                of("actor/desk.main", "Refuse", "refused: d"),
            ]
        );
        let listed: Taken = alice.received()[0].read();
        assert_eq!(
            listed,
            Taken {
                labels: vec!["a".into(), "c".into()],
                parts: 2,
                stored: vec!["a".into(), "c".into()],
            }
        );
    }

    /// A desk that declines its key ends at once, and every message queued for it did not run,
    /// each saying that the actor has ended, and why.
    #[test]
    fn messages_queued_for_an_actor_that_ended_did_not_run() {
        let world = World::new();
        let bob = world.player("bob").connect(&world.actor("sender", "main"));
        bob.send(&SenderCommand::Burst {
            desk: "closed".into(),
        })
        .expect("the sender ran the command");
        jamfox::test::advance(Duration::from_millis(10));

        let ended = "not run: this actor has ended: this desk is closed";
        assert_eq!(
            heard(&bob),
            [
                of("actor/desk.closed", "Take", ended),
                of("actor/desk.closed", "Refuse", ended),
                of("actor/desk.closed", "Fly", ended),
                of("actor/desk.closed", "Take", ended),
                of("actor/desk.closed", "Refuse", ended),
            ]
        );
    }

    /// A message refused after it was accepted crashes the quantum that handled it, which loses
    /// the whole quantum, the messages handled before it in the batch among them; the runtime
    /// then hands them over again one at a time, and the one that crashes alone is dropped. So the sender hears
    /// it failed, never refused, and the desk keeps the two it took and nothing of the one it
    /// refused late.
    #[test]
    fn a_message_refused_after_it_was_accepted_crashes_and_the_rest_are_taken() {
        let world = World::new();
        let alice = world.player("alice").connect(&world.actor("desk", "main"));
        let bob = world.player("bob").connect(&world.actor("sender", "main"));
        bob.send(&SenderCommand::Late {
            desk: "main".into(),
        })
        .expect("the sender ran the command");

        let ((), crashes) = allow_crashes(|| jamfox::test::advance(Duration::from_millis(10)));
        alice
            .send(&DeskCommand::List)
            .expect("the desk ran the command");

        // The batch the burst arrived in crashed, and then `Late` crashed alone.
        assert_eq!(crashes.len(), 2, "{crashes:?}");
        assert!(
            crashes.iter().all(|c| c.actor.ends_with("desk.main")),
            "{crashes:?}"
        );
        assert_eq!(
            heard(&bob),
            [of(
                "actor/desk.main",
                "Late",
                "the receiver crashed on it, or could not start"
            )]
        );
        let listed: Taken = alice.received()[0].read();
        assert_eq!(
            listed,
            Taken {
                labels: vec!["a".into(), "c".into()],
                parts: 0,
                stored: vec!["a".into(), "c".into()],
            }
        );
    }
}
