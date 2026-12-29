use std::io::Cursor;

use super::*;

/// A folder of its own for one test, removed with it, and so is the one beside it that
/// [`zipped`] writes to.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("flexspeak-zip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn scratch(&self) -> PathBuf {
        self.0.with_extension("scratch")
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::remove_dir_all(self.scratch());
    }
}

/// Bytes that don't compress.
fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    })
    .flatten()
    .take(length)
    .collect()
}

/// Bytes that do, and differ from place to place.
fn words(length: usize) -> Vec<u8> {
    (0u32..)
        .flat_map(|n| format!("line {n} of the raid log, pull {}\n", n / 7).into_bytes())
        .take(length)
        .collect()
}

fn zipped(folder: &Folder, most: u64) -> Result<Zipped, Failure> {
    let file = scratch(&folder.scratch()).unwrap();
    zip_into(file, &folder.0, most, 3, &AtomicBool::new(false), &|_| {})
}

/// What the `zip` crate finds in it: names and contents, each checked against its CRC.
fn read(zipped: &Zipped) -> Vec<(String, Vec<u8>)> {
    let mut file = &*zipped.file;
    assert_eq!(file.metadata().unwrap().len(), zipped.size);
    file.rewind().unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    (0..archive.len())
        .map(|n| {
            let mut entry = archive.by_index(n).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            assert_eq!(entry.size(), bytes.len() as u64);
            (entry.name().unwrap().into_owned(), bytes)
        })
        .collect()
}

#[test]
fn a_folder_comes_back_out_of_its_zip_as_it_was() {
    let folder = Folder::new("whole");
    // Text and noise mixed in one file: some blocks deflate, others are stored.
    let mut mixed = words(BLOCK + 10);
    mixed.extend(noise(2 * BLOCK));
    mixed.extend(words(BLOCK / 2));
    let files = [
        ("Größe 名.txt", words(5_000)),
        ("a.bin", noise(700)),
        ("b.empty", Vec::new()),
        ("c.exact", words(BLOCK)),
        ("d.over", words(BLOCK + 1)),
        ("e.twice", noise(2 * BLOCK)),
        ("f.mixed", mixed),
        ("sub/deep/z.txt", b"deep".to_vec()),
        ("sub/y.txt", b"not so deep".to_vec()),
    ];
    for (name, bytes) in &files {
        folder.write(name, bytes);
    }
    std::fs::create_dir_all(folder.0.join("sub/nothing")).unwrap();

    let zipped = zipped(&folder, u64::MAX).unwrap();
    let bytes: u64 = files.iter().map(|(_, bytes)| bytes.len() as u64).sum();
    assert_eq!(zipped.held, Count { files: 9, bytes });
    assert!(zipped.size < bytes, "{} of {bytes}", zipped.size);
    let out = read(&zipped);
    let names: Vec<&str> = out.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Größe 名.txt",
            "a.bin",
            "b.empty",
            "c.exact",
            "d.over",
            "e.twice",
            "f.mixed",
            "sub/y.txt",
            "sub/deep/z.txt",
            "sub/nothing/",
        ],
        "a folder's files first, by name, and no path above it"
    );
    for (name, bytes) in &files {
        let (_, found) = out.iter().find(|(out, _)| out == name).unwrap();
        assert!(found == bytes, "{name} differs");
    }
}

#[test]
fn a_folder_is_counted_and_its_links_are_left_out() {
    let folder = Folder::new("count");
    folder.write("a.txt", &[1; 300]);
    folder.write("sub/b.txt", &[2; 50]);
    let outside = Folder::new("outside");
    outside.write("secret.txt", &[3; 9]);
    #[cfg(windows)]
    let linked = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(folder.0.join("junction"))
        .arg(&outside.0)
        .output()
        .is_ok_and(|output| output.status.success());
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside.0, folder.0.join("junction")).is_ok();
    assert!(linked, "the test makes a link");

    let held = Arc::new(());
    let wanted = Arc::downgrade(&held);
    let whole = Count {
        files: 2,
        bytes: 350,
    };
    assert_eq!(count(&folder.0, 1000, &wanted, &|_| {}), Ok(whole));
    assert_eq!(zipped(&folder, u64::MAX).unwrap().held, whole);

    // Over the limit, the rest isn't looked at; taken out of the box, neither.
    let over = count(&folder.0, 299, &wanted, &|_| {}).unwrap();
    assert_eq!(over.files, 1);
    drop(held);
    let dropped = count(&folder.0, 1000, &wanted, &|_| {}).unwrap();
    assert_eq!(dropped.files, 1);

    let gone = count(&folder.0.join("gone"), 1000, &wanted, &|_| {});
    assert!(
        matches!(&gone, Err(Failure::Broke(why, io::ErrorKind::NotFound)) if why.starts_with("gone can't be read")),
        "{gone:?}"
    );
}

#[test]
fn a_file_bigger_than_its_folder_said_is_zipped_whole() {
    let folder = Folder::new("grown");
    let bytes = words(2 * BLOCK + 5);
    folder.write("log.txt", &bytes);
    let (jobs, queue) = channel::<Job>();
    let queue = Mutex::new(queue);
    let zipped = std::thread::scope(|scope| {
        scope.spawn(|| work(&queue));
        let cancel = AtomicBool::new(false);
        let mut line = Line {
            jobs,
            parts: VecDeque::new(),
            busy: 0,
            most_busy: 2,
            zip: Archive::new(scratch(&folder.scratch()).unwrap()),
            open: None,
            held: Count::default(),
            cancel: &cancel,
            on_progress: &|_| {},
            paced: Paced::new(),
            started: Instant::now(),
        };
        let mut found = Walk::new(&folder.0).next().unwrap().unwrap();
        found.size = 12;
        line.add(found).unwrap();
        line.finish().unwrap()
    });
    assert_eq!(zipped.held.bytes, bytes.len() as u64);
    assert!(read(&zipped) == [("log.txt".to_owned(), bytes)]);
}

#[test]
fn zipping_stops_when_told_and_past_the_limit() {
    let folder = Folder::new("stop");
    for n in 0..40 {
        folder.write(&format!("{n:02}.bin"), &noise(200_000));
    }
    let cancel = AtomicBool::new(true);
    let stopped = zip_into(
        scratch(&folder.scratch()).unwrap(),
        &folder.0,
        u64::MAX,
        2,
        &cancel,
        &|_| {},
    );
    assert_eq!(stopped.unwrap_err(), Failure::Stopped);

    let over = zipped(&folder, 1_000_000).unwrap();
    assert!(over.size > 1_000_000 && over.size < 3_000_000);
}

#[test]
fn the_zip_is_gone_once_nobody_holds_it() {
    let place = Folder::new("gone");
    std::fs::write(place.0.join("left-by-a-power-cut.zip"), b"PK").unwrap();
    let mut file = scratch(&place.0).unwrap();
    file.write_all(b"held").unwrap();
    // A second one leaves the first alone, which is still in use.
    let second = scratch(&place.0).unwrap();
    file.rewind().unwrap();
    let mut held = String::new();
    file.read_to_string(&mut held).unwrap();
    assert_eq!(held, "held");
    drop((file, second));
    assert_eq!(std::fs::read_dir(&place.0).unwrap().count(), 0);
}

/// More files than a plain zip can count, and sizes past 32 bits, as other programs read
/// them.
#[test]
fn a_zip_past_the_old_limits_uses_the_64_bit_records() {
    let found = |name: String| Found {
        path: PathBuf::new(),
        name,
        size: 0,
        modified: None,
        mode: 0,
    };
    let mut zip = Archive::new(Cursor::new(Vec::new()));
    for n in 0..70_000 {
        zip.whole(&found(format!("{n}")), false, 0, 0, &[]).unwrap();
    }
    let (bytes, size) = zip.finish().unwrap();
    assert_eq!(bytes.get_ref().len() as u64, size);
    let archive = zip::ZipArchive::new(bytes).unwrap();
    assert_eq!(archive.len(), 70_000);

    // A file listed as big keeps its sizes in the 64-bit field, however small it is.
    let mut zip = Archive::new(Cursor::new(Vec::new()));
    let big = found("big.bin".into());
    let mut open = zip.start(&big, BIG).unwrap();
    let mut press = Press {
        raw: words(9_000),
        ..Press::default()
    };
    let mut data = Vec::new();
    assert!(press.deflate(0, true, &mut data));
    let piece = press.piece(0, data, true, None);
    zip.append(&mut open, &piece).unwrap();
    zip.end(&big, open).unwrap();
    let (bytes, _) = zip.finish().unwrap();
    let mut archive = zip::ZipArchive::new(bytes).unwrap();
    let mut out = Vec::new();
    archive.by_index(0).unwrap().read_to_end(&mut out).unwrap();
    assert!(out == words(9_000));

    // A header past 4 GB is found through the same field.
    let far = 5_000_000_000;
    let record = Record {
        found: &big,
        deflated: false,
        crc: 0,
        size: 6_000_000_000,
        packed: 6_000_000_001,
    };
    let line = record.line(true, far).unwrap();
    let extra = &line[46 + big.name.len()..];
    assert_eq!(extra[..4], [1, 0, 24, 0]);
    let wide: Vec<u64> = extra[4..]
        .chunks(8)
        .map(|value| u64::from_le_bytes(value.try_into().unwrap()))
        .collect();
    assert_eq!(wide, [6_000_000_000, 6_000_000_001, far]);
}

/// Times a real folder against the `zip` crate's one thread, which `FLEXSPEAK_ZIP_ALONE`
/// leaves out, and copies the zip to `FLEXSPEAK_ZIP_OUT`, to be opened with something else:
/// `FLEXSPEAK_ZIP=<folder> cargo test --release … times_a_folder -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, of a folder named in FLEXSPEAK_ZIP"]
fn times_a_folder() {
    let folder = PathBuf::from(std::env::var_os("FLEXSPEAK_ZIP").expect("a folder"));
    let place = Folder::new("times");
    let held = Arc::new(());
    let started = Instant::now();
    let counted = count(&folder, u64::MAX, &Arc::downgrade(&held), &|_| {}).unwrap();
    println!("{counted:?} in {:?}", started.elapsed());

    let file = scratch(&place.0).unwrap();
    let started = Instant::now();
    let never = AtomicBool::new(false);
    let zipped = zip_into(file, &folder, u64::MAX, WORKERS, &never, &|_| {}).unwrap();
    println!("here: {} bytes in {:?}", zipped.size, started.elapsed());
    if let Some(out) = std::env::var_os("FLEXSPEAK_ZIP_OUT") {
        (&*zipped.file).rewind().unwrap();
        io::copy(&mut &*zipped.file, &mut File::create(out).unwrap()).unwrap();
    }

    if std::env::var_os("FLEXSPEAK_ZIP_ALONE").is_none() {
        let started = Instant::now();
        let mut zip = zip::ZipWriter::new(BufWriter::new(scratch(&place.0).unwrap()));
        for found in Walk::new(&folder) {
            let found = found.unwrap();
            let options = zip::write::SimpleFileOptions::default().large_file(found.size > BIG);
            if !found.is_folder() {
                zip.start_file(found.name, options).unwrap();
                io::copy(&mut File::open(found.path).unwrap(), &mut zip).unwrap();
            }
        }
        let size = zip.finish().unwrap().stream_position().unwrap();
        println!("the zip crate: {size} bytes in {:?}", started.elapsed());
    }
}
