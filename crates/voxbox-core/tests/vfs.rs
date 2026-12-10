//! The in-memory file system without a disk behind it (the browser): a file nobody gave it is reported as not
//! found, not tried on a disk that isn't there. (A file of its own: `set_memory_only` holds for the whole process.)

use std::io::Read;
use std::path::Path;

use voxbox_core::vfs;

#[test]
fn without_a_disk_an_unheld_file_is_not_found() {
    // a file that is on this disk, but not held: memory-only must not read it from there
    let on_disk = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert!(vfs::open(&on_disk).is_ok(), "read from disk while the disk is used");
    vfs::set_memory_only(true);
    let e = vfs::open(&on_disk).err().expect("not held, so not found");
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    assert!(e.to_string().contains("the page wasn't given this file"), "{e}");

    vfs::insert("/held/data.dat", b"voxels".to_vec());
    let mut s = String::new();
    vfs::open(Path::new("/held/data.dat")).unwrap().read_to_string(&mut s).unwrap();
    assert_eq!(s, "voxels");
}
