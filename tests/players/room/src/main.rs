//! The test game's room, `room.<name>`: it tells each player who connects the handle they connected
//! with, and a player who asks who is here, both as the instance's start found them and as they are
//! now. It keeps nothing, so every instance starts afresh from who the actor has been told of.

use jamfox::{Actor, Ctx, Error, Manual, Pending, Player, PlayerId, Refusal, Setup};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Room = "room": jamfox::Nothing, key String; }

/// What a player tells the room.
#[derive(Serialize, Deserialize)]
enum Command {
    /// Sends the player a `Here`.
    Who,
}

/// Sent to a player as they connect: the handle the room was given with them.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Hello {
    handle: String,
}

/// Who is here, each as their id and handle, sorted by id.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Here {
    /// As the instance's start found them.
    at_start: Vec<(String, String)>,
    /// As of the command.
    now: Vec<(String, String)>,
}

fn listed(players: Vec<Player>) -> Vec<(String, String)> {
    players
        .into_iter()
        .map(|player| (player.id.to_string(), player.profile.handle))
        .collect()
}

struct RoomGame {
    at_start: Vec<(String, String)>,
}

impl Actor for RoomGame {
    type Command = Command;
    type Type = Room;
    // Started on every instance, so that what a start finds is what this instance's start found.
    type Persistence = Manual;

    fn start(setup: &mut Setup, _key: String) -> Result<Self, Error> {
        Ok(RoomGame {
            at_start: listed(setup.players()),
        })
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        let hello = Hello {
            handle: player.profile.handle.clone(),
        };
        ctx.send(&player.id, hello)
            .expect("a handle is well within a message's limits");
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        match command {
            Command::Who => {
                let (room, ctx) = state.accept();
                let here = Here {
                    at_start: room.at_start.clone(),
                    now: listed(ctx.players()),
                };
                ctx.send(&player, here)
                    .expect("a test's few players are well within a message's limits");
                Ok(())
            }
        }
    }
}

fn main() {
    jamfox::run::<RoomGame>()
}

#[cfg(test)]
mod tests {
    use jamfox::test::{Player, World, profile};

    use super::{Command, Hello, Here};

    /// The handles each `Hello` the player has been sent since the last read named.
    fn hellos(player: &Player) -> Vec<String> {
        player
            .received()
            .iter()
            .filter(|message| message.kind() == "Hello")
            .map(|message| message.read::<Hello>().handle)
            .collect()
    }

    fn who(player: &Player) -> Here {
        player
            .send(&Command::Who)
            .expect("the room ran the command");
        let received = player.received();
        let here = received
            .iter()
            .find(|message| message.kind() == "Here")
            .expect("the room said who is here");
        here.read()
    }

    fn pair(id: &str, handle: &str) -> (String, String) {
        (id.to_owned(), handle.to_owned())
    }

    #[test]
    fn a_player_connected_by_id_alone_arrives_with_their_id_as_their_handle() {
        let world = World::new();
        let alice = world.actor("room", "a").connect("alice");

        assert_eq!(hellos(&alice), ["alice"]);
    }

    #[test]
    fn a_player_connected_with_a_profile_arrives_with_it() {
        let world = World::new();
        let room = world.actor("room", "a");
        let alice = room.connect_as("alice", &profile("ada-l"));
        let bob = room.connect("bob");

        assert_eq!(hellos(&alice), ["ada-l"]);
        assert_eq!(hellos(&bob), ["bob"]);
        assert_eq!(who(&bob).now, [pair("alice", "ada-l"), pair("bob", "bob")]);
    }

    /// A new instance knows every player the actor was told of, each with the profile they
    /// connected with, from its start on, with nothing for the game to keep and no connect.
    #[test]
    fn after_an_eviction_the_start_lists_each_player_with_their_profile() {
        let world = World::new();
        let room = world.actor("room", "a");
        let alice = room.connect_as("alice", &profile("ada-l"));
        let bob = room.connect("bob");
        assert_eq!(hellos(&alice), ["ada-l"]);
        assert_eq!(who(&bob).at_start, []);

        room.evict();
        let here = who(&bob);

        assert_eq!(here.at_start, [pair("alice", "ada-l"), pair("bob", "bob")]);
        assert_eq!(here.now, here.at_start);
        // Nobody connected again: the eviction was not theirs to notice.
        assert!(hellos(&alice).is_empty());
    }

    /// A profile a test names for a player already connected elsewhere in the world is their
    /// connection's from then on, as a page's is: the actor it connects them to is given it, an
    /// actor they were already connected to keeps the one it was given, and the next actor they
    /// connect to with no profile named is given it too.
    #[test]
    fn a_profile_named_for_a_connected_player_is_their_connections_from_then_on() {
        let world = World::new();
        let (a, b) = (world.actor("room", "a"), world.actor("room", "b"));
        let at_a = a.connect("alice");
        let at_b = b.connect_as("alice", &profile("ada-l"));

        assert_eq!(hellos(&at_a), ["alice"]);
        assert_eq!(hellos(&at_b), ["ada-l"]);
        assert_eq!(who(&at_a).now, [pair("alice", "alice")]);

        at_a.disconnect();
        let again = a.connect("alice");

        assert_eq!(hellos(&again), ["ada-l"]);
        assert_eq!(who(&again).now, [pair("alice", "ada-l")]);
    }

    /// Once a player has left every actor of the world, nothing of their last profile remains:
    /// connecting them by id alone gives the handle that is their id again.
    #[test]
    fn a_player_who_left_every_actor_arrives_by_id_alone_with_their_id_as_their_handle() {
        let world = World::new();
        let a = world.actor("room", "a");
        a.connect_as("alice", &profile("ada-l")).disconnect();
        let again = a.connect("alice");

        assert_eq!(hellos(&again), ["alice"]);
    }
}
