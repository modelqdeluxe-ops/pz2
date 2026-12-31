//! Multiplayer support.
//!
//! - The client's offline network data: the saved server list and its
//!   accounts (`zombie.network.Server`, `zombie.network.Account` and
//!   `zombie.savefile.AccountDBHelper`).
//! - The packet type table every game message is framed with
//!   (`zombie.network.PacketTypes`) and the role capabilities it checks
//!   (`zombie.characters.Capability`).
//! - [`raknet`]: a pure-Rust RakNet transport replacing the native library,
//!   and [`client`], a client connection over a UDP socket.
//! - [`buffer`] and [`packets`]: game packet bodies in the original's byte
//!   layout.

pub mod account_db;
pub mod buffer;
pub mod capability;
pub mod client;
pub mod crypt;
pub mod datetime;
pub mod door;
pub mod host;
pub mod link;
pub mod packet_types;
pub mod outside;
pub mod packets;
pub mod raknet;
pub mod server;
pub mod sign;

/// Bytes nobody can guess: the standard library seeds its maps with chance
/// of the system's.
pub fn chance<const N: usize>() -> [u8; N] {
    use std::hash::{BuildHasher, Hasher};
    let state = std::collections::hash_map::RandomState::new();
    let mut out = [0; N];
    for (i, part) in out.chunks_mut(8).enumerate() {
        let mut h = state.build_hasher();
        h.write_usize(i);
        part.copy_from_slice(&h.finish().to_le_bytes()[..part.len()]);
    }
    out
}

pub use account_db::AccountDb;
pub use capability::Capability;
pub use datetime::LocalDateTime;
pub use packet_types::{PacketPriority, PacketReliability, PacketSetting, PacketType};
pub use server::{Account, AccountRef, Server};
