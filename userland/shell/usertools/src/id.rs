//! `id`: user and group ids with their names.
#![no_std]
#![no_main]

extern crate alloc;

use rt::user;

rt::entry!(main);

fn main() -> i32 {
    let (uid, gid) = (user::uid(), user::gid());
    let name = user::name_of(uid).map(|n| alloc::format!("({})", n)).unwrap_or_default();
    let group = user::group_name(gid).map(|n| alloc::format!("({})", n)).unwrap_or_default();
    rt::println!("uid={}{} gid={}{}", uid, name, gid, group);
    0
}
