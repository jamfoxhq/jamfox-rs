// map/src/main.rs
use jamfox::{
    Actor, Ctx, Error, Main, Manual, Pending, Player, PlayerId, Refusal, Setup, Store, within,
};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Map = "map": jamfox::Nothing, key Main; }

const WIDTH: u16 = 320;
const HEIGHT: u16 = 180;
/// The map's size, one bit a tile, and the size of each row's chunk, are the stored format: a later
/// version that changes either migrates the rows.
const SIZE: usize = WIDTH as usize * HEIGHT as usize / 8;
const CHUNK: usize = 800;
const ROWS: &str = "map";

#[derive(Serialize, Deserialize)]
enum Command {
    /// Turns the tile at `x`, `y` on or off.
    Set { x: u16, y: u16, on: bool },
}

/// A row, one chunk of the map; and what a player who connects is sent, the whole map.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Bits {
    #[serde(with = "jamfox::bytes")]
    bits: Vec<u8>,
}

/// What every player is sent when a tile changes.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Tile {
    x: u16,
    y: u16,
    on: bool,
}

struct Bitmap {
    bits: Vec<u8>,
}

/// Chunk `i`'s key, padded so that the keys' bytewise order is their numbers' order.
fn key(i: usize) -> String {
    format!("{i:02}")
}

impl Bitmap {
    /// The map from its rows. A chunk with no row is all off, so a new map has no rows.
    fn load(store: &Store) -> Result<Bitmap, Error> {
        let mut bits = vec![0; SIZE];
        for (i, part) in bits.chunks_mut(CHUNK).enumerate() {
            if let Some(chunk) = store.get::<Bits>(ROWS, &key(i))? {
                if chunk.bits.len() != part.len() {
                    return Err(format!(
                        "chunk {i} is {} bytes, not {}",
                        chunk.bits.len(),
                        part.len()
                    )
                    .into());
                }
                part.copy_from_slice(&chunk.bits);
            }
        }
        Ok(Bitmap { bits })
    }

    /// Turns a tile on or off, and writes the one chunk that holds it.
    fn set(&mut self, store: &mut Store, x: u16, y: u16, on: bool) {
        let tile = usize::from(y) * usize::from(WIDTH) + usize::from(x);
        let (byte, bit) = (tile / 8, 1 << (tile % 8));
        if on {
            self.bits[byte] |= bit;
        } else {
            self.bits[byte] &= !bit;
        }
        let i = byte / CHUNK;
        let part = &self.bits[i * CHUNK..SIZE.min((i + 1) * CHUNK)];
        let chunk = Bits {
            bits: part.to_vec(),
        };
        store
            .set(ROWS, &key(i), &chunk)
            .expect("a chunk is 809 bytes, within a row's limit");
    }
}

impl Actor for Bitmap {
    type Command = Command;
    type Type = Map;
    type Persistence = Manual;

    // A Manual actor starts on every instance, so this stitches the map together each time.
    fn start(setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Bitmap::load(setup.store())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        let map = Bits {
            bits: self.bits.clone(),
        };
        ctx.send(&player.id, map)
            .expect("7,209 bytes is within a message's 64 KiB");
    }

    fn on_command(
        state: Pending<'_, Self>,
        _player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        let Command::Set { x, y, on } = command;
        state.check(within("Set.x", x, 0..WIDTH))?;
        state.check(within("Set.y", y, 0..HEIGHT))?;
        let (map, ctx) = state.accept();
        map.set(ctx.store_mut(), x, y, on);
        ctx.send_all(Tile { x, y, on })
            .expect("a tile is a few bytes");
        Ok(())
    }
}

fn main() {
    jamfox::run::<Bitmap>()
}

#[cfg(test)]
mod tests {
    use jamfox::test::{Connection, World, encoded_size, store};

    use super::*;

    fn received<T: serde::de::DeserializeOwned>(player: &Connection) -> T {
        let mut received = player.received();
        assert_eq!(received.len(), 1, "one message");
        received.remove(0).read()
    }

    #[test]
    fn a_chunk_is_809_bytes_as_a_row() {
        assert_eq!(
            encoded_size(&Bits {
                bits: vec![0xff; CHUNK]
            }),
            809
        );
    }

    #[test]
    fn the_map_comes_back_after_an_eviction() {
        let world = World::new();
        let map = world.actor("map", "main");
        let ada = world.player("ada").connect(&map);
        assert_eq!(received::<Bits>(&ada).bits, vec![0; SIZE]);

        let tile = Tile {
            x: 319,
            y: 179,
            on: true,
        };
        ada.send(&Command::Set {
            x: 319,
            y: 179,
            on: true,
        })
        .expect("the map ran the command");
        assert_eq!(received::<Tile>(&ada), tile);
        ada.disconnect();

        map.evict();
        let bo = world.player("bo").connect(&map);
        let mut expected = vec![0; SIZE];
        expected[SIZE - 1] = 0x80;
        assert_eq!(received::<Bits>(&bo).bits, expected);
    }

    #[test]
    fn changing_one_tile_writes_one_row() {
        let mut store = store();
        let mut map = Bitmap {
            bits: vec![0; SIZE],
        };

        // Line 20 begins chunk 1.
        map.set(&mut store, 5, 20, true);

        let keys: Vec<String> = store
            .list::<Bits>(ROWS, "")
            .map(|row| row.unwrap().0)
            .collect();
        assert_eq!(keys, ["01"]);
        assert_eq!(Bitmap::load(&store).unwrap().bits, map.bits);
    }
}
