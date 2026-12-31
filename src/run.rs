//! Running an actor: making its state, keeping it as its persistence says, and handing the
//! handlers every batch.

use std::fmt::Display;

use crate::frame::{
    ACTOR, ACTOR_SERVICE, CONNECT, Channel, DISCONNECT, FAILED, FIRED, JAMFOX, Message,
    NO_DOCUMENT, PLAYER, REBUILD, REFUSED, Reader, START, STUBS, TIMERS, UNAVAILABLE, UNDELIVERED,
};
use crate::persistence::Keep;
use crate::{
    Actor, ActorType, Ctx, Decline, Pending, PlayerId, Reason, Refusal, Setup, Stub, Timer,
    Unhandled, command,
};

/// Runs `A` for as long as the instance lives. `main` calls it and does nothing else.
///
/// On each new instance it makes the state, then calls [`Actor::resume`], then hands the handlers
/// every event that comes. What it keeps of the state across instances is `A`'s
/// [`Persistence`](Actor::Persistence)'s to say. A [`Snapshot`](crate::Snapshot) actor's state is
/// restored from the one the SDK saved, or made by [`Actor::start`] when there is none, and saved
/// at the end of every quantum that changed it. A [`Manual`](crate::Manual) actor's is made by
/// [`Actor::start`] on every instance, and the SDK keeps nothing of it: the start's commit deletes
/// any state a Snapshot build of it saved, once `start` and `resume` have had it to read.
pub fn run<A: Actor>() -> ! {
    const {
        assert!(
            A::EVENTS_PER_COMMIT > 0,
            "Actor::EVENTS_PER_COMMIT must be at least 1"
        )
    };
    // Before anything reaches the runtime, so that a game that could never read a command fails
    // its start saying why, rather than failing every command it is sent.
    if let Err(advice) = command::shape::<A::Command>() {
        fail_start(advice);
    }
    if let Err(advice) = command::shape::<MessageOf<A>>() {
        fail_start(advice.replace("Command", "Message"));
    }
    let (channel, start) = Channel::open();
    for line in &start.left_out {
        eprintln!("jamfox: {line}");
    }
    if let Err(why) = own_type::<A>(&start.me) {
        fail_start(why);
    }
    let key = own_key::<A>(&start.me);
    let mut setup: Setup = Ctx::new(channel, start);
    let key = match key {
        Ok(key) => key,
        Err(why) => end_at_once(setup, &why),
    };
    let (mut kept, restored) = <A::Persistence as Keep<A>>::restore();
    let mut state = match restored {
        Some(state) => state,
        None => match A::start(&mut setup, key) {
            Ok(state) => state,
            Err(e) => match declined(&*e) {
                Some(reason) => end_at_once(setup, &reason),
                None => fail_start(e),
            },
        },
    };
    if let Err(e) = state.resume(&mut setup) {
        fail_start(e);
    }
    <A::Persistence as Keep<A>>::started();
    let mut ctx: Ctx = setup.into_kind();
    loop {
        <A::Persistence as Keep<A>>::keep(&mut kept, &state);
        for (index, message) in ctx.next(A::EVENTS_PER_COMMIT).into_iter().enumerate() {
            ctx.dispatching(index);
            dispatch(&mut state, &mut ctx, &mut kept, message);
        }
    }
}

/// Why `start` declined its key, when `error` is a [`Decline`] or has one in its `source` chain:
/// a game whose `start` wraps its errors, in an enum of its own or in `anyhow`, declines as one
/// that returns the `Decline` bare.
fn declined(error: &(dyn std::error::Error + 'static)) -> Option<String> {
    std::iter::successors(Some(error), |e| e.source())
        .find_map(|e| e.downcast_ref::<Decline>())
        .map(|decline| decline.reason().to_owned())
}

/// What `A`'s persistence holds of its state between commits.
type Kept<A> = <<A as Actor>::Persistence as Keep<A>>::Kept;

/// What other actors may send an actor of `A`'s type.
type MessageOf<A> = <<A as Actor>::Type as ActorType>::Message;

/// Whether the runtime started this actor as the type it declares, by its own address, `address`;
/// or why not, for the start to fail on. A crate whose `actor_types!` name is not its
/// `[actors.<name>]` in `jamfox.toml` would otherwise start, and every stub it made to its own
/// type would name a type the game does not have. An address that names no actor, or no type, is
/// [`own_key`]'s to answer.
fn own_type<A: Actor>(address: &str) -> Result<(), String> {
    let Some(stub) = Stub::at(address) else {
        return Ok(());
    };
    let declared = <A::Type as ActorType>::NAME;
    if stub.actor_type() == declared {
        return Ok(());
    }
    Err(format!(
        "the runtime started this actor as {stub}, of the type {:?}, but its crate declares its \
         type as {declared:?}; make its name in actor_types! the one jamfox.toml gives it under \
         [actors]",
        stub.actor_type()
    ))
}

/// This actor's key, read from its own address, `address`, as its type writes keys; or why it cannot
/// be: an address that names no actor, or a key its type does not read, or reads as another, so
/// that two spellings of one key are never two actors.
fn own_key<A: Actor>(address: &str) -> Result<<A::Type as ActorType>::Key, String> {
    // An embedder that names no actor, as the runtime's own tests do, gives it the key its type
    // reads from no text, if it reads one: a `String` key's is empty.
    if address.is_empty() {
        return <A::Type as ActorType>::decode("").ok_or_else(|| {
            "the runtime named no actor, and its type reads no key from none".into()
        });
    }
    let stub = Stub::at(address).ok_or_else(|| {
        format!("the runtime named this actor {address:?}, which is no actor's address")
    })?;
    let text = stub.key_text();
    <A::Type as ActorType>::decode(text)
        .filter(|key| <A::Type as ActorType>::encode(key).is_ok_and(|written| written == text))
        .ok_or_else(|| format!("{stub}'s key, {text:?}, is not one its type writes"))
}

/// What an actor that is no actor of its type does in place of its game, `why` being why: one whose
/// key its type does not read, which a page made by naming a key its type would never write, say,
/// or one whose start [declined](Decline) its key. It ends at once, in its start, so that its key
/// holds no place in its world, and answers whatever command or message was queued for it as one
/// that did not run, saying that the actor has ended and why, its handlers never run. Nothing new
/// reaches an actor that has ended.
///
/// What a declining start pushed before it declined, a timer it set say, is taken back first, so
/// that the end is all the start's commit sends. Its store writes are not: each reached the runtime
/// as it was made, so they commit with the end, and go when the ended actor is deleted.
fn end_at_once(setup: Setup, why: &str) -> ! {
    eprintln!("jamfox: {why}, so the actor ends");
    let sentence = format!("this actor has ended: {why}");
    let mut ctx: Ctx = setup.into_kind();
    ctx.discard();
    ctx.end();
    loop {
        for (index, message) in ctx.next(u32::MAX).into_iter().enumerate() {
            // A player's command and another actor's message are the frames an answer is for,
            // whoever sent them, and every other frame is passed over.
            if let Ok(message) = message
                && let Some((PLAYER | ACTOR, _)) = message.from.split_once('/')
            {
                ctx.dispatching(index);
                ctx.fail(&sentence);
            }
        }
    }
}

/// Hands one message to its handler, by whom it is from and of what kind. A refusal, or a message
/// this build cannot handle, never stops the batch.
fn dispatch<A: Actor>(
    state: &mut A,
    ctx: &mut Ctx,
    kept: &mut Kept<A>,
    message: Result<Message, String>,
) {
    let message = match message {
        Ok(message) => message,
        Err(what) => return disagree(what),
    };
    match message.from.split_once('/') {
        Some((PLAYER, id)) => from_player(state, ctx, id, &message),
        Some((ACTOR, _)) => from_actor(state, ctx, &message),
        Some((JAMFOX, STUBS)) => from_stubs(state, ctx, &message),
        Some((JAMFOX, TIMERS)) => from_timers(state, ctx, kept, &message),
        Some((JAMFOX, ACTOR_SERVICE)) => from_actor_service(&message),
        Some((JAMFOX, _)) => disagree(format_args!(
            "a message came from {:?}, a service this build takes nothing from",
            message.from
        )),
        // Another realm's message is not the runtime's to have got wrong: once actors message each
        // other, it is a peer's, which a rebuild against the runtime would not change.
        Some(_) => eprintln!(
            "jamfox: a message from {:?}, which this build takes no messages from",
            message.from
        ),
        None => disagree(format_args!(
            "a message came from {:?}, which is not an address",
            message.from
        )),
    }
}

/// A command from the player whose id is `id`: decoded, then accepted or refused by the actor; or,
/// when it does not decode, answered as one that did not run, with a sentence saying why, and the
/// batch goes on.
fn from_player<A: Actor>(state: &mut A, ctx: &mut Ctx, id: &str, message: &Message) {
    let Some(player) = PlayerId::new(id.to_owned()) else {
        return disagree(format_args!(
            "a command came from a player whose id is {} bytes, where a player's id is 1 to {}",
            id.len(),
            crate::player::ID_LIMIT
        ));
    };

    ctx.handling(message.at);
    match command::decode::<A::Command>(&message.kind, &message.payload) {
        Ok(command) => {
            if let Err(refusal) = A::on_command(Pending::new(state, ctx), player, command) {
                answer_refusal(ctx, &refusal, "command");
            }
        }
        // Not the game's refusal: its code never saw the command.
        Err(why) => ctx.fail(&format!("the game could not read this command: {why}")),
    }
}

/// A message from another actor: decoded, then taken or refused by the actor, or answered as one
/// that did not run when it does not decode, as a command is.
fn from_actor<A: Actor>(state: &mut A, ctx: &mut Ctx, message: &Message) {
    let Some(from) = Stub::at(&message.from) else {
        return disagree(format_args!(
            "a message came from {:?}, which names no actor",
            message.from
        ));
    };
    ctx.handling(message.at);
    match command::decode::<MessageOf<A>>(&message.kind, &message.payload) {
        Ok(decoded) => {
            if let Err(refusal) = A::on_message(Pending::new(state, ctx), from, decoded) {
                answer_refusal(ctx, &refusal, "message");
            }
        }
        Err(why) => ctx.fail(&format!(
            "the game could not read this message: {}",
            why.replace("command", "message")
        )),
    }
}

/// Refuses the `what`, `"command"` or `"message"`, that its handler, `on_<what>`, returned
/// `refusal` for; or crashes the quantum when the handler had accepted it, so that a refused
/// command still has changed nothing ([`Pending`]).
fn answer_refusal(ctx: &mut Ctx, refusal: &Refusal, what: &str) {
    if ctx.accepted() {
        panic!(
            "jamfox: on_{what} returned Err after accept() had taken the {what}, which can no \
             longer be refused, so the quantum crashes and keeps nothing it did; refuse before \
             accept(), and return Ok(()) after it"
        );
    }
    ctx.refuse(&refusal.reason);
}

/// A message from `jamfox/actor`, which replies to nothing this build sends it: a runtime that
/// knows `End` and not `Answer` takes an answer for a request of a kind it does not know, and
/// replies `Unavailable` a batch later. Every refusal and failure would then reach its sender as
/// taken, so the actor crashes, saying to update the `jamfox` command, rather than carry on as if
/// its answers had been heard. The answer that met the old runtime first was already taken.
fn from_actor_service(message: &Message) {
    if message.kind == UNAVAILABLE {
        eprintln!("jamfox: {OLD_RUNTIME}");
        std::process::abort();
    }
    unknown(&message.kind, &message.from);
}

/// What an actor built with this SDK says on a runtime from before `Answer`, and what to do.
const OLD_RUNTIME: &str = "the runtime running this actor is older than its SDK: it does not know \
     Answer, the message the SDK tells it what came of a command with, so a command this actor \
     refused or could not run was taken as handled; update the jamfox command to its latest \
     release";

/// An `Undelivered` from `jamfox/stubs`: one of this actor's messages will never be delivered,
/// which reaches `on_unhandled`.
fn undelivered<A: Actor>(state: &mut A, ctx: &mut Ctx, message: &Message) {
    let mut fields = Reader::new(&message.payload);
    let read = (|| {
        let to = fields.text("receiver")?;
        let why = fields.text("reason")?;
        // Each appended to the notice in v0, so a runtime from before then leaves it out.
        let kind = fields.appended_text("kind")?.unwrap_or_default();
        let detail = fields.appended_bytes("detail")?;
        Ok::<_, String>((to, why, kind, detail))
    })();
    let (to, why, kind, detail) = match read {
        Ok(read) => read,
        Err(why) => return unreadable(message, why),
    };
    let Some(to) = Stub::at(to) else {
        return unreadable(message, format!("its receiver {to:?} names no actor"));
    };
    let why = match (why, detail) {
        ("NoSuchActor", _) => Unhandled::NoSuchActor,
        ("TooManyActors", _) => Unhandled::TooManyActors,
        ("TooBig", _) => Unhandled::TooBig,
        (REFUSED, Some(reason)) => Unhandled::Refused(Reason::new(reason.to_vec())),
        (REFUSED, None) => return unreadable(message, "its refusal carries no reason".into()),
        // A sentence the receiver's SDK gave; with none, its handler crashed on the message.
        (FAILED, Some(sentence)) => {
            Unhandled::NotRun(String::from_utf8_lossy(sentence).into_owned())
        }
        (FAILED, None) => Unhandled::Failed,
        (other, _) => Unhandled::Undelivered(other.to_owned()),
    };
    ctx.handling(message.at);
    state.on_unhandled(ctx, to, kind, &message.meta, why);
}

/// A message from `jamfox/stubs`: a peer arriving or leaving, of which a player's reaches the
/// actor and any other's is passed over, or one of the actor's messages never to be delivered. The
/// start comes only first, and [`Channel::open`](crate::frame::Channel::open) takes it. A player
/// arrives with their document, which the runtime always gives for a player; a connect that
/// carries one that does not read is said on stderr as any message that does not read is, and
/// one that carries none, as a runtime from before documents sends, is said on stderr with what
/// to do about that. Neither reaches a handler.
fn from_stubs<A: Actor>(state: &mut A, ctx: &mut Ctx, message: &Message) {
    if message.kind == UNDELIVERED {
        return undelivered(state, ctx, message);
    }
    let mut fields = Reader::new(&message.payload);
    let arrived = match message.kind.as_str() {
        CONNECT => true,
        DISCONNECT => false,
        START => return disagree("jamfox/stubs sent a second Start"),
        other => return unknown(other, &message.from),
    };
    let peer = match fields.peer("peer") {
        Ok(read) => read,
        Err(why) => return unreadable(message, why),
    };
    // Only players hold stubs to an actor for now; another realm's peer is one this build has no
    // handler for.
    let Some(player) = peer else {
        return;
    };
    if arrived {
        let player = match fields.document(&player) {
            Ok(Some(player)) => player,
            Ok(None) => {
                return eprintln!(
                    "jamfox: a Connect from jamfox/stubs carries no document for player/{player}; \
                     {NO_DOCUMENT}"
                );
            }
            Err(why) => return unreadable(message, why),
        };
        ctx.handling(message.at);
        ctx.connected(player.clone());
        state.on_connect(ctx, &player);
    } else {
        ctx.handling(message.at);
        ctx.disconnected(&player);
        state.on_disconnect(ctx, player);
    }
}

/// A message from `jamfox/timers`: a timer's firing.
fn from_timers<A: Actor>(state: &mut A, ctx: &mut Ctx, kept: &mut Kept<A>, message: &Message) {
    if message.kind != FIRED {
        return unknown(&message.kind, &message.from);
    }
    let mut fields = Reader::new(&message.payload);
    let read = fields.text("name").and_then(|name| {
        let set_for = fields.instant("instant set for")?;
        Ok((name.to_owned(), set_for))
    });
    let (name, set_for) = match read {
        Ok(read) => read,
        Err(why) => return unreadable(message, why),
    };
    // The message's own instant is when the timer fell due, which reaches nothing in the SDK: a
    // firing's event time is the instant its timer was set for, `Timer::at`, which is what a
    // repeating timer keeps its phase by.
    ctx.handling(set_for);
    ctx.fire(state, Timer { name, at: set_for }, kept);
}

/// Says that a runtime service sent a kind of message this build does not know.
fn unknown(kind: &str, from: &str) {
    disagree(format_args!(
        "{from} sent a message of kind {kind:?}, which this build does not know"
    ));
}

/// Says that a runtime service's message did not hold what its kind carries.
fn unreadable(message: &Message, why: String) {
    disagree(format_args!(
        "a {} from {} could not be read: {why}",
        message.kind, message.from
    ));
}

/// Says on stderr that the runtime handed over something this build cannot have asked for, and
/// carries on with the rest of the batch: a crash would end the instance and have the batch's
/// messages handed over again one at a time, only for this one to be dropped once it crashed
/// alone.
fn disagree(what: impl Display) {
    eprintln!("jamfox: {what}; {REBUILD}");
}

/// Fails the start: says why on stderr and traps, so that nothing the start did commits.
pub(crate) fn fail_start(why: impl Display) -> ! {
    eprintln!("jamfox: start failed: {why}");
    std::process::abort()
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};

    use super::*;
    use crate::encoding;
    use crate::frame::{Address, Out, Payload, answer, time};
    use crate::{Error, Manual, Next, Player};

    /// An actor type that writes down every handler call.
    #[derive(Default)]
    struct Log {
        seen: Vec<String>,
    }

    #[derive(Deserialize)]
    enum Command {
        Say { text: String },
        Refuse { why: String },
        Late,
        Arm { name: String },
        Quiet,
        End,
        Who,
    }

    #[derive(Serialize)]
    struct Said {
        text: String,
    }

    /// What other actors may send the log.
    #[derive(Serialize, Deserialize)]
    enum Note {
        Seat { n: u32 },
        Turn,
        Late,
    }

    crate::actor_types! { Logged = "log": Note, key String; }

    fn names(ctx: &Ctx) -> String {
        let players = ctx.players();
        players
            .iter()
            .map(|player| format!("{} ({})", player.id, player.profile.handle))
            .collect::<Vec<_>>()
            .join(",")
    }

    impl Actor for Log {
        type Command = Command;
        type Type = Logged;
        type Persistence = Manual;

        fn start(_: &mut Setup, _: String) -> Result<Self, Error> {
            Ok(Log::default())
        }

        fn on_message(state: Pending<'_, Self>, from: Stub, note: Note) -> Result<(), Refusal> {
            match note {
                Note::Seat { n } => state.accept().0.seen.push(format!("{from} seated {n}")),
                Note::Turn => return Err(state.refuse("not now")),
                // A refusal made before accepting, returned after it.
                Note::Late => {
                    let refusal = state.refuse("too late");
                    let _ = state.accept();
                    return Err(refusal);
                }
            }
            Ok(())
        }

        fn on_unhandled(&mut self, _: &mut Ctx, to: Stub, kind: &str, meta: &[u8], why: Unhandled) {
            let meta = String::from_utf8_lossy(meta);
            self.seen
                .push(format!("{kind} to {to} with {meta}: {why:?}"));
        }

        fn on_command(
            state: Pending<'_, Self>,
            player: PlayerId,
            command: Command,
        ) -> Result<(), Refusal> {
            match command {
                Command::Say { text } => {
                    let (log, ctx) = state.accept();
                    log.seen.push(format!("{player} said {text}"));
                    ctx.send(&player, Said { text }).unwrap();
                }
                Command::Refuse { why } => return Err(state.refuse(why)),
                // A refusal made before accepting, returned after it.
                Command::Late => {
                    let refusal = state.refuse("too late");
                    let _ = state.accept();
                    return Err(refusal);
                }
                Command::Arm { name } => state.accept().1.set_timer(&name, time(9)),
                Command::Quiet => {}
                Command::End => state.accept().1.end(),
                Command::Who => {
                    let (log, ctx) = state.accept();
                    let who = ctx.player(&player).map_or_else(
                        || "nobody here".to_owned(),
                        |here| format!("{} ({})", here.id, here.profile.handle),
                    );
                    log.seen.push(format!("{player} is {who}"));
                }
            }
            Ok(())
        }

        fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
            let at = ctx.event_time();
            self.seen.push(format!(
                "{} as {} connected at {at:?}, to {}",
                player.id,
                player.profile.handle,
                names(ctx)
            ));
        }

        fn on_disconnect(&mut self, ctx: &mut Ctx, player: PlayerId) {
            self.seen.push(format!("{player} left {}", names(ctx)));
        }

        fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
            let at = ctx.event_time();
            self.seen.push(format!(
                "{} fired at {at:?}, for {:?}",
                timer.name, timer.at
            ));
            if timer.name == "again" {
                ctx.set_timer("again", time(20));
            }
            Next::Done
        }
    }

    fn message(from: &str, kind: &str, at: u64, meta: &[u8], payload: Payload) -> Message {
        Message {
            from: from.to_owned(),
            kind: kind.to_owned(),
            at: time(at),
            meta: meta.to_vec(),
            payload: payload.into_bytes(),
        }
    }

    /// `json` as a page's client writes the value it holds, or nothing for no text.
    fn mp(json: &str) -> Vec<u8> {
        if json.is_empty() {
            return Vec::new();
        }
        let value: serde_json::Value = serde_json::from_str(json).expect("the test's JSON");
        rmp_serde::to_vec(&value).expect("a JSON value writes")
    }

    /// A command from `from`, with `meta`, whose payload holds what `json` does.
    fn command_with(from: &str, meta: &[u8], kind: &str, json: &str) -> Result<Message, String> {
        Ok(Message {
            from: format!("player/{from}"),
            kind: kind.to_owned(),
            at: time(1),
            meta: meta.to_vec(),
            payload: mp(json),
        })
    }

    fn command(from: &str, kind: &str, payload: &str) -> Result<Message, String> {
        command_with(from, b"", kind, payload)
    }

    /// The document of a player whose handle is `handle`, as the platform writes it.
    fn document(handle: &str) -> Vec<u8> {
        format!(r#"{{"profile":{{"handle":"{handle}"}}}}"#).into_bytes()
    }

    /// A connect of `player`, whose handle is their id.
    fn connect(player: &str, at: u64) -> Result<Message, String> {
        connect_as(player, player, at)
    }

    /// A connect of `player`, whose handle is `handle`.
    fn connect_as(player: &str, handle: &str, at: u64) -> Result<Message, String> {
        let payload = Payload::default()
            .text(&format!("player/{player}"))
            .bytes(&document(handle));
        Ok(message("jamfox/stubs", "Connect", at, b"", payload))
    }

    fn disconnect(player: &str, at: u64) -> Result<Message, String> {
        let payload = Payload::default().text(&format!("player/{player}"));
        Ok(message("jamfox/stubs", "Disconnect", at, b"", payload))
    }

    /// A firing of timer `name`, set for instant 2 and due at 3.
    fn fired(name: &str) -> Result<Message, String> {
        let payload = Payload::default().text(name).u64(2);
        Ok(message("jamfox/timers", "Fired", 3, b"", payload))
    }

    /// `out` as the outbox holds it.
    fn to(player: &str, kind: &str, meta: &[u8], payload: &[u8]) -> Vec<u8> {
        Out {
            to: &[Address::player(player)],
            kind,
            meta,
            payload,
        }
        .encode()
    }

    /// Dispatches `messages` in order, as one batch, and returns what the actor saw and the outbox
    /// they wrote.
    fn handle(messages: Vec<Result<Message, String>>) -> (Vec<String>, Vec<u8>) {
        let (mut state, mut ctx) = (Log::default(), Ctx::unattached());
        for (index, message) in messages.into_iter().enumerate() {
            ctx.dispatching(index);
            dispatch(&mut state, &mut ctx, &mut (), message);
        }
        (state.seen, ctx.written())
    }

    /// The answer refusing the frame at `frame` for `reason`, a sentence.
    fn refused(frame: u64, reason: &str) -> Vec<u8> {
        answer(frame, REFUSED, &encoding::sentence(reason))
    }

    /// The answer saying the frame at `frame` did not run, for `sentence`.
    fn failed(frame: u64, sentence: &str) -> Vec<u8> {
        answer(frame, FAILED, sentence.as_bytes())
    }

    /// A message whose sender's type is no actor type's name, a slug, is passed over: no handler
    /// hears it and nothing goes back, since no reply could reach a sender no game can have.
    #[test]
    fn a_message_from_a_type_that_is_no_slug_is_passed_over() {
        let seat = || Payload::default().raw(&mp(r#"{"n":2}"#));
        let (seen, written) = handle(
            [
                "actor/lobby/x.main",
                "actor/Lobby.main",
                "actor/-lobby.main",
            ]
            .into_iter()
            .map(|from| Ok(message(from, "Seat", 1, b"s", seat())))
            .collect(),
        );
        assert!(seen.is_empty(), "{seen:?}");
        assert!(written.is_empty());
    }

    /// Another actor's message reaches `on_message`, decoded; one it refuses is answered with the
    /// reason, and one the build cannot read as one that did not run, with a sentence, as a command
    /// it cannot read is, each at its own place in the batch.
    #[test]
    fn a_message_from_an_actor_reaches_on_message_and_is_answered_at_its_place() {
        let json = |text: &str| Payload::default().raw(&mp(text));
        let (seen, written) = handle(vec![
            Ok(message(
                "actor/lobby.main",
                "Seat",
                1,
                b"s",
                json(r#"{"n":2}"#),
            )),
            Ok(message(
                "actor/lobby.main",
                "Turn",
                1,
                b"t",
                Payload::default(),
            )),
            Ok(message(
                "actor/lobby.main",
                "Fly",
                1,
                b"f",
                Payload::default(),
            )),
        ]);

        assert_eq!(seen, ["actor/lobby.main seated 2"]);
        let answers = [
            refused(1, "not now"),
            failed(
                2,
                "the game could not read this message: no handler for message Fly; this game \
                 takes Seat, Turn, Late",
            ),
        ];
        assert_eq!(written, answers.concat());
    }

    /// Each notice that one of the actor's messages did not run reaches `on_unhandled`, with the
    /// message's kind and meta: a refusal with the receiver's reason, a failure with the
    /// receiver's sentence, or with none for a crash, and one never delivered with the runtime's
    /// reason. A refusal that carries no reason is none the runtime writes, and reaches no handler.
    #[test]
    fn every_notice_reaches_on_unhandled_with_what_the_receiver_said() {
        let notice = |why: &str, detail: Option<&[u8]>| {
            let notice = Payload::default()
                .text("actor/table.main")
                .text(why)
                .text("Seat");
            let notice = match detail {
                Some(detail) => notice.bytes(detail),
                None => notice,
            };
            Ok(message("jamfox/stubs", "Undelivered", 1, b"m", notice))
        };
        let (seen, written) = handle(vec![
            notice("Refused", Some(&encoding::sentence("full"))),
            notice("Failed", Some(b"this actor has ended: closed")),
            notice("Failed", None),
            notice("NoSuchActor", None),
            notice("Refused", None),
        ]);

        assert_eq!(
            seen,
            [
                r#"Seat to actor/table.main with m: Refused(Reason("full"))"#,
                r#"Seat to actor/table.main with m: NotRun("this actor has ended: closed")"#,
                "Seat to actor/table.main with m: Failed",
                "Seat to actor/table.main with m: NoSuchActor",
            ]
        );
        assert!(written.is_empty());
    }

    /// A message of kind `Refused` from another actor is a message like any other, which this
    /// build reads as its `Message` or answers as one it could not read: refusals come back as
    /// notices.
    #[test]
    fn a_message_named_refused_is_a_message_like_any_other() {
        let (seen, written) = handle(vec![Ok(message(
            "actor/table.main",
            "Refused",
            1,
            b"",
            Payload::default().raw(&encoding::sentence("full")),
        ))]);

        assert!(seen.is_empty());
        assert_eq!(
            written,
            failed(
                0,
                "the game could not read this message: no handler for message Refused; this game \
                 takes Seat, Turn, Late",
            )
        );
    }

    /// An answer names its frame by its place in the batch, every frame counted, whatever it is,
    /// as the runtime counts the batch's frames done.
    #[test]
    fn an_answer_names_its_frame_by_its_place_among_every_frame_of_the_batch() {
        let (_, written) = handle(vec![
            connect("bob", 1),
            command("bob", "Refuse", r#"{"why":"one"}"#),
            fired("t"),
            Err("an inbox frame could not be read: its kind is cut short".to_owned()),
            command("bob", "Quiet", ""),
            command("bob", "Fly", ""),
            command("bob", "Refuse", r#"{"why":"six"}"#),
        ]);

        let answers = [
            refused(1, "one"),
            failed(
                5,
                "the game could not read this command: no handler for command Fly; this game \
                 takes Say, Refuse, Late, Arm, Quiet, End, Who",
            ),
            refused(6, "six"),
        ];
        assert_eq!(written, answers.concat());
    }

    /// A reply from `jamfox/actor` is one a runtime from before `Answer` gives, which this build
    /// cannot run on; anything else from it is a disagreement, said on stderr, and the batch goes on.
    #[test]
    fn a_message_from_jamfox_actor_but_unavailable_is_a_disagreement() {
        let (seen, written) = handle(vec![
            Ok(message("jamfox/actor", "Ended", 1, b"", Payload::default())),
            command("bob", "Say", r#"{"text":"after"}"#),
        ]);
        assert_eq!(seen, ["bob said after"]);
        assert_eq!(written, to("bob", "Said", b"", &mp(r#"{"text":"after"}"#)));
    }

    /// Every payload the runtime writes, as this build knows it.
    fn from_the_runtime() -> Vec<(&'static str, &'static str, &'static [u8], Payload)> {
        vec![
            (
                "jamfox/stubs",
                "Connect",
                b"",
                Payload::default().text("player/bob").bytes(&document("bo")),
            ),
            (
                "jamfox/stubs",
                "Disconnect",
                b"",
                Payload::default().text("player/bob"),
            ),
            (
                "jamfox/stubs",
                "Undelivered",
                b"x",
                Payload::default()
                    .text("actor/tavern.main")
                    .text("Refused")
                    .text("Seat")
                    .bytes(b"\xa4full"),
            ),
            (
                "jamfox/timers",
                "Fired",
                b"",
                Payload::default().text("t").u64(2),
            ),
        ]
    }

    /// A field a newer runtime appends to any of its payloads is passed over: each reaches its
    /// handler as it would without it, rather than being dropped as one this build cannot read.
    #[test]
    fn a_payload_with_fields_appended_reaches_its_handler_as_without_them() {
        let messages = |appended: bool| {
            from_the_runtime()
                .into_iter()
                .map(|(from, kind, meta, payload)| {
                    let payload = if appended {
                        payload.u64(7).text("new")
                    } else {
                        payload
                    };
                    Ok(message(from, kind, 3, meta, payload))
                })
                .collect()
        };

        let (seen, written) = handle(messages(true));

        assert_eq!((seen.clone(), written.clone()), handle(messages(false)));
        assert_eq!(seen.len(), from_the_runtime().len(), "{seen:?}");
    }

    /// An `Undelivered` from a runtime older than its `kind`, which ends after its reason, still
    /// reaches `on_unhandled`, with no kind; one cut short inside its kind does not read.
    #[test]
    fn an_undelivered_without_its_kind_reaches_on_unhandled_with_none() {
        let without = Payload::default().text("actor/tavern.main").text("TooBig");
        let cut = Payload::default()
            .text("actor/tavern.main")
            .text("TooBig")
            .raw(&[9, 0, 0, 0, b'S']);
        let (seen, written) = handle(vec![
            Ok(message("jamfox/stubs", "Undelivered", 1, b"x", without)),
            Ok(message("jamfox/stubs", "Undelivered", 1, b"y", cut)),
        ]);

        assert_eq!(seen, [" to actor/tavern.main with x: TooBig"]);
        assert!(written.is_empty());
    }

    /// An `Undelivered` whose reason this build does not know still tells the sender its message
    /// will never run, naming the runtime's reason.
    #[test]
    fn an_undelivered_for_a_reason_this_build_does_not_know_reaches_on_unhandled() {
        let notice = Payload::default()
            .text("actor/tavern.main")
            .text("Evicted")
            .text("Seat");
        let (seen, written) = handle(vec![Ok(message(
            "jamfox/stubs",
            "Undelivered",
            1,
            b"x",
            notice,
        ))]);

        assert_eq!(
            seen,
            [r#"Seat to actor/tavern.main with x: Undelivered("Evicted")"#]
        );
        assert!(written.is_empty());
    }

    #[test]
    fn the_players_change_before_the_handler_of_a_connect_or_a_disconnect_runs() {
        let (seen, written) = handle(vec![
            connect("bob", 5),
            connect("alice", 6),
            disconnect("bob", 7),
        ]);
        assert_eq!(
            seen,
            [
                format!("bob as bob connected at {:?}, to bob (bob)", time(5)),
                format!(
                    "alice as alice connected at {:?}, to alice (alice),bob (bob)",
                    time(6)
                ),
                "bob left alice (alice)".to_owned(),
            ]
        );
        assert!(written.is_empty());
    }

    #[test]
    fn a_connect_is_handled_every_time_it_comes() {
        let (seen, _) = handle(vec![connect("bob", 5), connect("bob", 5)]);
        assert_eq!(seen.len(), 2);
    }

    /// A player's document reaches `on_connect` as their `Player`, whatever else it holds: a
    /// section, or a member of the profile, this build does not know is passed over.
    #[test]
    fn a_connect_reaches_on_connect_as_the_player_its_document_says() {
        let fuller = Payload::default()
            .text("player/carol")
            .bytes(br#"{"friends":["bob"],"profile":{"avatar":"c.png","handle":"cee"}}"#);
        let (seen, written) = handle(vec![
            connect_as("bob", "bo-1", 5),
            Ok(message("jamfox/stubs", "Connect", 6, b"", fuller)),
        ]);
        assert_eq!(
            seen,
            [
                format!("bob as bo-1 connected at {:?}, to bob (bo-1)", time(5)),
                format!(
                    "carol as cee connected at {:?}, to bob (bo-1),carol (cee)",
                    time(6)
                ),
            ]
        );
        assert!(written.is_empty());
    }

    /// A player who is here connecting again with another profile, who changed their handle say,
    /// is that player from then on, in `on_connect` and in `ctx.players()`, and is still one
    /// player.
    #[test]
    fn a_second_connect_replaces_the_players_profile() {
        let (seen, _) = handle(vec![
            connect_as("bob", "bo", 5),
            connect("alice", 6),
            connect_as("bob", "robert", 7),
            disconnect("alice", 8),
        ]);
        assert_eq!(
            seen,
            [
                format!("bob as bo connected at {:?}, to bob (bo)", time(5)),
                format!(
                    "alice as alice connected at {:?}, to alice (alice),bob (bo)",
                    time(6)
                ),
                format!(
                    "bob as robert connected at {:?}, to alice (alice),bob (robert)",
                    time(7)
                ),
                "alice left bob (robert)".to_owned(),
            ]
        );
    }

    /// `ctx.player` finds the sender among the players by id, with the profile of their latest
    /// connect, and finds nobody for a player who never connected or has left.
    #[test]
    fn a_player_is_found_by_id_only_while_here() {
        let (seen, _) = handle(vec![
            command("carol", "Who", ""),
            connect_as("bob", "bo", 2),
            connect("alice", 3),
            command("bob", "Who", ""),
            connect_as("bob", "robert", 4),
            command("bob", "Who", ""),
            disconnect("bob", 5),
            command("bob", "Who", ""),
            command("alice", "Who", ""),
        ]);
        assert_eq!(
            seen[..],
            [
                "carol is nobody here".to_owned(),
                format!("bob as bo connected at {:?}, to bob (bo)", time(2)),
                format!(
                    "alice as alice connected at {:?}, to alice (alice),bob (bo)",
                    time(3)
                ),
                "bob is bob (bo)".to_owned(),
                format!(
                    "bob as robert connected at {:?}, to alice (alice),bob (robert)",
                    time(4)
                ),
                "bob is bob (robert)".to_owned(),
                "bob left alice (alice)".to_owned(),
                "bob is nobody here".to_owned(),
                "alice is alice (alice)".to_owned(),
            ]
        );
    }

    /// A connect of a player with no document, or with one that does not read as a player's,
    /// reaches no handler, and the player is not taken to be here; the batch goes on. Another
    /// realm's peer is passed over whatever follows it.
    #[test]
    fn a_connect_whose_document_does_not_read_reaches_no_handler() {
        let with = |document: &[u8]| {
            let payload = Payload::default().text("player/bob").bytes(document);
            Ok(message("jamfox/stubs", "Connect", 1, b"", payload))
        };
        let (seen, written) = handle(vec![
            Ok(message(
                "jamfox/stubs",
                "Connect",
                1,
                b"",
                Payload::default().text("player/bob"),
            )),
            with(b"{}"),
            with(b"42"),
            with(br#"{"profile":{"name":"bo"}}"#),
            Ok(message(
                "jamfox/stubs",
                "Connect",
                1,
                b"",
                Payload::default().text("actor/lobby.main").raw(b"??"),
            )),
            connect("alice", 2),
        ]);
        assert_eq!(
            seen,
            [format!(
                "alice as alice connected at {:?}, to alice (alice)",
                time(2)
            )]
        );
        assert!(written.is_empty());
    }

    #[test]
    fn an_accepted_command_runs_and_one_neither_accepted_nor_refused_changes_nothing() {
        let (seen, written) = handle(vec![
            command("bob", "Say", r#"{"text":"hi"}"#),
            command("bob", "Quiet", ""),
        ]);
        assert_eq!(seen, ["bob said hi"]);
        assert_eq!(written, to("bob", "Said", b"", &mp(r#"{"text":"hi"}"#)));
    }

    /// An end is one frame to the runtime's `jamfox/actor`, which its commit keeps.
    #[test]
    fn an_end_is_an_end_to_jamfox_actor() {
        let (seen, written) = handle(vec![command("bob", "End", "")]);
        let end = Out {
            to: &[Address::jamfox(crate::frame::ACTOR_SERVICE)],
            kind: crate::frame::END,
            meta: &[],
            payload: &[],
        }
        .encode();
        assert!(seen.is_empty());
        assert_eq!(written, end);
    }

    /// A refusal is the command's answer, with its reason as the SDK encodes one, and the
    /// command's meta, which is the page's own, goes nowhere.
    #[test]
    fn a_refusal_is_the_commands_answer_with_its_reason() {
        let (seen, written) = handle(vec![command_with(
            "bob",
            &[0xFF, 0, 7],
            "Refuse",
            r#"{"why":"no"}"#,
        )]);
        assert!(seen.is_empty());
        assert_eq!(written, refused(0, "no"));
    }

    /// Each command begins unaccepted, so one refused after another was accepted, in the same
    /// batch, is refused as any other.
    #[test]
    fn a_refusal_after_an_earlier_commands_accept_is_a_refusal() {
        let (seen, written) = handle(vec![
            command("bob", "Say", r#"{"text":"hi"}"#),
            command("bob", "Refuse", r#"{"why":"no"}"#),
        ]);
        assert_eq!(seen, ["bob said hi"]);
        let said = to("bob", "Said", b"", &mp(r#"{"text":"hi"}"#));
        assert_eq!(written, [said, refused(1, "no")].concat());
    }

    /// A handler that returns `Err` after accepting crashes the quantum, even having changed
    /// nothing, since an accepted command can no longer be refused.
    #[test]
    #[should_panic(
        expected = "jamfox: on_command returned Err after accept() had taken the command, which can \
                    no longer be refused, so the quantum crashes and keeps nothing it did; refuse before \
                    accept(), and return Ok(()) after it"
    )]
    fn a_command_refused_after_it_was_accepted_crashes() {
        handle(vec![command("bob", "Late", "")]);
    }

    #[test]
    #[should_panic(
        expected = "jamfox: on_message returned Err after accept() had taken the message, which can \
                    no longer be refused, so the quantum crashes and keeps nothing it did; refuse before \
                    accept(), and return Ok(()) after it"
    )]
    fn a_message_refused_after_it_was_accepted_crashes() {
        handle(vec![Ok(message(
            "actor/lobby.main",
            "Late",
            1,
            b"",
            Payload::default(),
        ))]);
    }

    /// A command the build cannot read was never the game's to refuse: it is answered as one that
    /// did not run, saying why, and the batch goes on.
    #[test]
    fn a_command_that_does_not_decode_did_not_run_and_the_batch_goes_on() {
        let (seen, written) = handle(vec![
            command("bob", "Bogus", ""),
            command("carol", "Say", r#"{"text":5}"#),
            command("bob", "Say", r#"{"text":"still here"}"#),
        ]);
        assert_eq!(seen, ["bob said still here"]);
        let unknown = failed(
            0,
            "the game could not read this command: no handler for command Bogus; this game takes \
             Say, Refuse, Late, Arm, Quiet, End, Who",
        );
        let undecodable = failed(
            1,
            "the game could not read this command: Say could not be decoded: invalid type: \
             integer `5`, expected a string",
        );
        let said = to("bob", "Said", b"", &mp(r#"{"text":"still here"}"#));
        assert_eq!(written, [unknown, undecodable, said].concat());
    }

    /// The runtime takes a handled firing's timer down at the commit, so the SDK writes nothing for
    /// it, and the rest of the batch reads it as gone, as the store will have it. The handler is
    /// told the instant the timer was set for, not the one it fell due at.
    #[test]
    fn a_handled_firing_reads_as_gone_and_writes_nothing() {
        let (mut state, mut ctx) = (Log::default(), Ctx::unattached());
        dispatch(&mut state, &mut ctx, &mut (), fired("t"));
        assert_eq!(
            state.seen,
            [format!("t fired at {:?}, for {:?}", time(2), time(2))]
        );
        assert_eq!(ctx.timer("t"), None);
        assert!(ctx.written().is_empty());
    }

    fn set(name: &str, at: u64) -> Vec<u8> {
        let payload = Payload::default().text(name).u64(at).into_bytes();
        Out {
            to: &[Address::jamfox("timers")],
            kind: "Set",
            meta: &[],
            payload: &payload,
        }
        .encode()
    }

    #[test]
    fn a_firing_whose_handler_set_its_timer_again_is_left_standing() {
        let (seen, written) = handle(vec![fired("again")]);
        assert_eq!(
            seen,
            [format!("again fired at {:?}, for {:?}", time(2), time(2))]
        );
        assert_eq!(written, set("again", 20));
    }

    #[test]
    fn a_firing_whose_name_the_batch_has_changed_is_passed_over() {
        let (seen, written) = handle(vec![
            command("bob", "Arm", r#"{"name":"t"}"#),
            fired("t"),
            fired("u"),
            fired("u"),
        ]);
        // t was set again before its firing came up; u's second firing reads it as gone.
        assert_eq!(
            seen,
            [format!("u fired at {:?}, for {:?}", time(2), time(2))]
        );
        assert_eq!(written, set("t", 9));
    }

    /// Messages this build cannot have been sent, one of each kind, and then a command.
    fn disagreements() -> Vec<Result<Message, String>> {
        let long = "x".repeat(65);
        vec![
            Ok(message(
                "jamfox/stubs",
                "Start",
                4,
                b"",
                Payload::default().u64(0),
            )),
            Ok(message("jamfox/stubs", "Pause", 1, b"", Payload::default())),
            Ok(message("jamfox/timers", "Set", 1, b"", Payload::default())),
            Ok(message("jamfox/llm", "Said", 1, b"", Payload::default())),
            Ok(message("nobody", "Hi", 1, b"", Payload::default())),
            command("", "Say", r#"{"text":"nobody"}"#),
            command(&long, "Say", r#"{"text":"too long"}"#),
            Ok(message(
                "jamfox/stubs",
                "Connect",
                1,
                b"",
                Payload::default(),
            )),
            Ok(message(
                "jamfox/stubs",
                "Connect",
                1,
                b"",
                Payload::default().text("player/bob"),
            )),
            Ok(message(
                "jamfox/stubs",
                "Connect",
                1,
                b"",
                Payload::default().text("player/bob").bytes(b"42"),
            )),
            Ok(message(
                "jamfox/profiles",
                "Found",
                1,
                b"bob",
                Payload::default().bytes(b"{}"),
            )),
            Err("an inbox frame could not be read: its kind is cut short".to_owned()),
            command("bob", "Say", r#"{"text":"after"}"#),
        ]
    }

    #[test]
    fn what_this_build_cannot_have_been_sent_reaches_no_handler_and_no_player() {
        let (seen, written) = handle(disagreements());
        // Each wrote a line to stderr instead, and the batch went on.
        assert_eq!(seen, ["bob said after"]);
        assert_eq!(written, to("bob", "Said", b"", &mp(r#"{"text":"after"}"#)));
    }

    /// A message from another realm reaches no handler either, and the batch goes on, but it is
    /// not the runtime's, so its line on stderr does not advise rebuilding.
    #[test]
    fn a_message_from_another_realm_reaches_no_handler() {
        let (seen, written) = handle(vec![
            Ok(message("elsewhere/x", "Hi", 1, b"", Payload::default())),
            command("bob", "Say", r#"{"text":"after"}"#),
        ]);
        assert_eq!(seen, ["bob said after"]);
        assert_eq!(written, to("bob", "Said", b"", &mp(r#"{"text":"after"}"#)));
    }

    /// Each message this build cannot have been sent is said on stderr, a `jamfox: ` line apiece
    /// ending in the advice to rebuild, and one from another realm in a line of its own without
    /// it. A test cannot read its own process's stderr, so this one starts this test binary again
    /// for itself alone, where it handles the messages, and reads what that process wrote. Not on
    #[test]
    fn an_actor_started_as_its_own_type_or_as_none_starts() {
        assert_eq!(own_type::<Log>("actor/log.main"), Ok(()));
        // The runtime's own tests name no actor.
        assert_eq!(own_type::<Log>(""), Ok(()));
        assert_eq!(own_key::<Log>("actor/log.main"), Ok("main".to_owned()));
    }

    #[test]
    fn an_actor_started_as_another_type_says_which_two() {
        assert_eq!(
            own_type::<Log>("actor/table.7"),
            Err(
                "the runtime started this actor as actor/table.7, of the type \"table\", but its \
                 crate declares its type as \"log\"; make its name in actor_types! the one \
                 jamfox.toml gives it under [actors]"
                    .to_owned()
            )
        );
    }

    /// wasm32-wasip1, which starts no processes.
    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn what_this_build_cannot_have_been_sent_is_said_on_stderr() {
        // Set in the process the test starts.
        const DISAGREEING: &str = "JAMFOX_SDK_TEST_DISAGREEING";
        if std::env::var_os(DISAGREEING).is_some() {
            let mut messages = disagreements();
            messages.insert(
                0,
                Ok(message("elsewhere/x", "Hi", 1, b"", Payload::default())),
            );
            handle(messages);
            return;
        }
        let me = std::env::current_exe().expect("a test knows where its binary is");
        let run = std::process::Command::new(me)
            .args([
                "--exact",
                "run::tests::what_this_build_cannot_have_been_sent_is_said_on_stderr",
                "--nocapture",
            ])
            .env(DISAGREEING, "1")
            .output()
            .expect("the test binary runs");

        assert!(run.status.success(), "{run:?}");
        let stderr = String::from_utf8_lossy(&run.stderr);
        let said: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with("jamfox: "))
            .collect();
        let line = |what: &str| format!("jamfox: {what}; {REBUILD}");
        assert_eq!(
            said,
            [
                "jamfox: a message from \"elsewhere/x\", which this build takes no messages from"
                    .to_owned(),
                line("jamfox/stubs sent a second Start"),
                line(
                    "jamfox/stubs sent a message of kind \"Pause\", which this build does not know"
                ),
                line(
                    "jamfox/timers sent a message of kind \"Set\", which this build does not know"
                ),
                line("a message came from \"jamfox/llm\", a service this build takes nothing from"),
                line("a message came from \"nobody\", which is not an address"),
                line(
                    "a command came from a player whose id is 0 bytes, where a player's id is 1 \
                     to 64"
                ),
                line(
                    "a command came from a player whose id is 65 bytes, where a player's id is \
                     1 to 64"
                ),
                line("a Connect from jamfox/stubs could not be read: its peer is cut short"),
                format!(
                    "jamfox: a Connect from jamfox/stubs carries no document for player/bob; \
                     {NO_DOCUMENT}"
                ),
                line(
                    "a Connect from jamfox/stubs could not be read: the document of player/bob \
                     does not read: invalid type: integer `42`, expected struct Document at line \
                     1 column 2"
                ),
                line(
                    "a message came from \"jamfox/profiles\", a service this build takes nothing \
                     from"
                ),
                line("an inbox frame could not be read: its kind is cut short"),
            ]
        );
    }

    /// `Unavailable` from `jamfox/actor` is how a runtime from before `Answer` answers one, so the
    /// actor crashes saying to update the `jamfox` command. It aborts, so this test starts this
    /// test binary again for itself alone, as the one above does. Not on wasm32-wasip1.
    #[cfg(not(target_os = "wasi"))]
    #[test]
    fn unavailable_from_jamfox_actor_crashes_saying_to_update_the_jamfox_command() {
        const OLD: &str = "JAMFOX_SDK_TEST_OLD_RUNTIME";
        if std::env::var_os(OLD).is_some() {
            let unavailable = Payload::default().text("no such kind");
            handle(vec![Ok(message(
                "jamfox/actor",
                "Unavailable",
                1,
                b"",
                unavailable,
            ))]);
            return;
        }
        let me = std::env::current_exe().expect("a test knows where its binary is");
        // The abort would otherwise leave a core file wherever the system writes them, often the
        // directory the tests run in, so on Unix the binary runs through a shell that sets the
        // core size limit to 0 first.
        #[cfg(unix)]
        let mut run = {
            let mut sh = std::process::Command::new("sh");
            sh.args(["-c", "ulimit -c 0 && exec \"$0\" \"$@\""]).arg(me);
            sh
        };
        #[cfg(not(unix))]
        let mut run = std::process::Command::new(me);
        let run = run
            .args([
                "--exact",
                "run::tests::unavailable_from_jamfox_actor_crashes_saying_to_update_the_jamfox_command",
                "--nocapture",
            ])
            .env(OLD, "1")
            .output()
            .expect("the test binary runs");

        assert!(!run.status.success(), "{run:?}");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            stderr.contains(
                "jamfox: the runtime running this actor is older than its SDK: it does not know \
                 Answer, the message the SDK tells it what came of a command with, so a command \
                 this actor refused or could not run was taken as handled; update the jamfox \
                 command to its latest release"
            ),
            "{stderr}"
        );
    }

    /// A game's own error, which wraps what went wrong and gives it as its source.
    #[derive(Debug)]
    enum StartError {
        Declined(Decline),
    }

    impl std::fmt::Display for StartError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("the start failed")
        }
    }

    impl std::error::Error for StartError {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            match self {
                StartError::Declined(decline) => Some(decline),
            }
        }
    }

    #[test]
    fn a_decline_declines_bare_or_anywhere_in_the_source_chain() {
        let bare: Error = Decline::new("off the map").into();
        assert_eq!(declined(&*bare).as_deref(), Some("off the map"));

        let wrapped: Error = StartError::Declined(Decline::new("region (99, 0)")).into();
        assert_eq!(declined(&*wrapped).as_deref(), Some("region (99, 0)"));

        let failed: Error = "the board did not load".into();
        assert_eq!(declined(&*failed), None);
    }
}
