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
    use jamfox::test::{Connection, World, profile};

    use super::{Command, Hello, Here};

    /// The handles each `Hello` the player has been sent since the last read named.
    fn hellos(player: &Connection) -> Vec<String> {
        player
            .received()
            .iter()
            .filter(|message| message.kind() == "Hello")
            .map(|message| message.read::<Hello>().handle)
            .collect()
    }

    fn who(player: &Connection) -> Here {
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
    fn a_player_made_by_id_alone_arrives_with_their_id_as_their_handle() {
        let world = World::new();
        let alice = world.player("alice").connect(&world.actor("room", "a"));

        assert_eq!(hellos(&alice), ["alice"]);
    }

    #[test]
    fn a_player_made_with_a_profile_arrives_with_it() {
        let world = World::new();
        let room = world.actor("room", "a");
        let alice = world.player_as("alice", &profile("ada-l")).connect(&room);
        let bob = world.player("bob").connect(&room);

        assert_eq!(hellos(&alice), ["ada-l"]);
        assert_eq!(hellos(&bob), ["bob"]);
        assert_eq!(who(&bob).now, [pair("alice", "ada-l"), pair("bob", "bob")]);
    }

    /// `try_connect` answers the connection where `connect` would give it, and the actor hears the
    /// player arrive the same way.
    #[test]
    fn try_connect_answers_the_connection() {
        let world = World::new();
        let alice = world.player_as("alice", &profile("ada-l"));
        let at_a = alice
            .try_connect(&world.actor("room", "a"))
            .expect("a test world turns no connect away");

        assert_eq!(hellos(&at_a), ["ada-l"]);
    }

    /// A new instance knows every player the actor was told of, each with the profile they
    /// connected with, from its start on, with nothing for the game to keep and no connect.
    #[test]
    fn after_an_eviction_the_start_lists_each_player_with_their_profile() {
        let world = World::new();
        let room = world.actor("room", "a");
        let alice = world.player_as("alice", &profile("ada-l")).connect(&room);
        let bob = world.player("bob").connect(&room);
        assert_eq!(hellos(&alice), ["ada-l"]);
        assert_eq!(who(&bob).at_start, []);

        room.evict();
        let here = who(&bob);

        assert_eq!(here.at_start, [pair("alice", "ada-l"), pair("bob", "bob")]);
        assert_eq!(here.now, here.at_start);
        // Nobody connected again: the eviction was not theirs to notice.
        assert!(hellos(&alice).is_empty());
    }

    /// One player connected to two actors has a connection to each, and each actor is given the
    /// player's one profile; what one actor sends reaches only that connection, and closing one
    /// leaves the other as it was.
    #[test]
    fn a_player_connected_to_two_actors_is_one_profile_at_each() {
        let world = World::new();
        let (a, b) = (world.actor("room", "a"), world.actor("room", "b"));
        let alice = world.player_as("alice", &profile("ada-l"));
        let at_a = alice.connect(&a);
        let at_b = alice.connect(&b);

        assert_eq!(hellos(&at_a), ["ada-l"]);
        assert_eq!(hellos(&at_b), ["ada-l"]);

        at_a.disconnect();

        assert_eq!(who(&at_b).now, [pair("alice", "ada-l")]);
        assert!(hellos(&at_b).is_empty());
    }

    /// A player who has left every actor of the world and connects again arrives with the same
    /// profile: it is the player's, not the connection's.
    #[test]
    fn a_player_who_left_every_actor_arrives_again_with_the_same_profile() {
        let world = World::new();
        let a = world.actor("room", "a");
        let alice = world.player_as("alice", &profile("ada-l"));
        alice.connect(&a).disconnect();
        let again = alice.connect(&a);

        assert_eq!(hellos(&again), ["ada-l"]);
        assert_eq!(who(&again).now, [pair("alice", "ada-l")]);
    }
}
