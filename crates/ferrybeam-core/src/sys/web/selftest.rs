//! A check of the web file system against the browser it runs in (feature
//! `web-self-test`; for a test page, not for a shipped build). Works in
//! `/selftest` of the mounted directory and removes it afterwards.

use std::{
    io::{self, Read, SeekFrom, Write},
    path::Path,
    time::Duration,
};

use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{fs, task::breathe, time};

const DIR: &str = "/selftest";

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

async fn agrees(what: &str) -> io::Result<()> {
    let differences = fs::audit(Path::new(DIR)).await?;
    if differences.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{what}: table and real tree differ: {}",
            differences.join("; ")
        )))
    }
}

fn check(ok: bool, what: &str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(format!("expected: {what}")))
    }
}

async fn names_and_folders() -> io::Result<()> {
    let dir = Path::new(DIR);
    fs::create_dir_all(dir.join("a/b/c"))?;
    check(fs::is_dir(dir.join("a/b")), "parents are created")?;
    fs::create_new(dir.join("a/one.txt"))?;
    let again = fs::create_new(dir.join("a/one.txt"));
    check(
        again.is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists),
        "a taken name is refused",
    )?;
    check(
        fs::create_new(dir.join("missing/x")).is_err(),
        "no file without its folder",
    )?;
    let mut listed: Vec<String> = fs::read_dir(dir.join("a"))?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<_>>()?;
    listed.sort();
    check(
        listed == ["b", "one.txt"],
        "only direct children are listed",
    )?;
    check(
        fs::remove_dir(dir.join("a")).is_err(),
        "a folder with content stays",
    )?;
    check(
        fs::canonicalize(dir.join("a/./b/../one.txt"))? == dir.join("a/one.txt"),
        "paths are normalised",
    )?;
    agrees("after creating").await
}

async fn bytes() -> io::Result<()> {
    let path = Path::new(DIR).join("a/big.bin");
    let data = pattern(3 * 1024 * 1024 + 17, 7);
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .await?;
    file.write_all(&data[..1_000_000]).await?;
    file.flush().await?;
    check(
        fs::metadata(&path)?.len() == 1_000_000,
        "the table follows a write",
    )?;
    file.write_all(&data[1_000_000..]).await?;
    file.sync_all().await?;
    check(
        file.metadata().await?.len() == data.len() as u64,
        "length of the open file",
    )?;
    // A second reader shares the handle and has a position of its own.
    let mut other = fs::File::open(&path).await?;
    file.seek(SeekFrom::Start(0)).await?;
    let mut back = vec![0u8; data.len()];
    file.read_exact(&mut back).await?;
    check(back == data, "what was written is read back")?;
    let mut head = [0u8; 16];
    other.read_exact(&mut head).await?;
    check(head == data[..16], "the second reader starts at the start")?;
    file.set_len(10).await?;
    check(fs::metadata(&path)?.len() == 10, "the table follows a cut")?;
    drop(file);
    drop(other);
    // A blocking section reads and writes with `std::io`.
    let mut blocking = fs::open_blocking(&path).await?;
    let mut all = Vec::new();
    blocking.read_to_end(&mut all)?;
    check(all == data[..10], "a blocking read sees the cut file")?;
    drop(blocking);
    let copy = Path::new(DIR).join("a/copy.bin");
    let mut to = fs::create_new_blocking(&copy).await?;
    to.write_all(&data[..5])?;
    let mut from = fs::open_blocking(&path).await?;
    let copied = fs::copy_blocking(&mut from, &mut to).await?;
    to.sync_all()?;
    drop((from, to));
    check(
        copied == 10 && fs::metadata(&copy)?.len() == 15,
        "copying appends what is left",
    )?;
    agrees("after writing").await
}

async fn renames() -> io::Result<()> {
    let dir = Path::new(DIR);
    fs::write(dir.join("a/b/small.txt"), b"small")?;
    fs::rename(dir.join("a/copy.bin"), dir.join("a/b/c/moved.bin"))?;
    check(!fs::is_file(dir.join("a/copy.bin")), "the old name is gone")?;
    check(
        fs::metadata(dir.join("a/b/c/moved.bin"))?.len() == 15,
        "the new name has the file",
    )?;
    // Onto an existing file: replaced.
    fs::rename(dir.join("a/big.bin"), dir.join("a/one.txt"))?;
    check(
        fs::metadata(dir.join("a/one.txt"))?.len() == 10,
        "a file replaces a file",
    )?;
    agrees("after renaming files").await?;
    // A folder with folders and files in it.
    fs::rename(dir.join("a"), dir.join("z"))?;
    check(!fs::is_dir(dir.join("a")), "the old folder is gone")?;
    check(
        fs::read(dir.join("z/b/small.txt"))? == b"small",
        "a small file keeps its content through a folder rename",
    )?;
    check(
        fs::metadata(dir.join("z/b/c/moved.bin"))?.len() == 15,
        "files move with their folder",
    )?;
    agrees("after renaming a folder").await?;
    let real = super::host::export_file(&dir.join("z/b/small.txt")).await?;
    check(real.size() == 5.0, "the real file is where the table says")
}

async fn open_files() -> io::Result<()> {
    let path = Path::new(DIR).join("z/held.bin");
    let mut held = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .await?;
    held.write_all(b"first").await?;
    // Removed while open, and the name used again at once.
    fs::remove_file(&path)?;
    fs::write(&path, b"second, longer")?;
    check(
        fs::metadata(&path)?.len() == 14,
        "the table has the new file",
    )?;
    let closing = n0_future::task::spawn(async move {
        time::sleep(Duration::from_millis(200)).await;
        drop(held);
    });
    // Opening waits for the removal, which waits for the old handle.
    let mut fresh = fs::File::open(&path).await?;
    let mut text = String::new();
    fresh.read_to_string(&mut text).await?;
    check(text == "second, longer", "the new file is not the old one")?;
    drop(fresh);
    let _ = closing.await;
    // Written at the start of an existing file.
    fs::write_synced(&path, &[b"SEC", b"OND"])?;
    check(
        fs::read(&path)? == b"SECOND, longer",
        "a synced write keeps the rest",
    )?;
    agrees("after reusing a name").await
}

async fn loops_give_way() -> io::Result<()> {
    // A loop over reads that are always ready must let a timer fire.
    let path = Path::new(DIR).join("z/loop.bin");
    fs::write(&path, pattern(4096, 1))?;
    let mut file = fs::File::open(&path).await?;
    let fired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = fired.clone();
    let timer = n0_future::task::spawn(async move {
        time::sleep(Duration::from_millis(30)).await;
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let started = time::Instant::now();
    let mut buf = [0u8; 4096];
    let mut reads = 0u64;
    while !fired.load(std::sync::atomic::Ordering::Relaxed) {
        file.seek(SeekFrom::Start(0)).await?;
        file.read_exact(&mut buf).await?;
        reads += 1;
        if started.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::other(format!(
                "a timer did not fire during {reads} reads"
            )));
        }
    }
    let _ = timer.await;
    // The same for a blocking section at its breathe points.
    let fired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = fired.clone();
    let timer = n0_future::task::spawn(async move {
        time::sleep(Duration::from_millis(30)).await;
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let started = time::Instant::now();
    while !fired.load(std::sync::atomic::Ordering::Relaxed) {
        breathe().await;
        if started.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::other("a timer did not fire between breaths"));
        }
    }
    let _ = timer.await;
    Ok(())
}

async fn removal() -> io::Result<()> {
    let dir = Path::new(DIR);
    fs::remove_file(dir.join("z/one.txt"))?;
    agrees("after removing a file").await?;
    fs::remove_dir_all(dir)?;
    check(!fs::is_dir(dir), "the folder is gone from the table")?;
    fs::settle().await;
    check(
        super::host::export_file(&dir.join("z/b/small.txt"))
            .await
            .is_err(),
        "and from the real tree",
    )
}

/// Runs the checks; one line per step, starting with `ok` or `FAILED`.
pub async fn self_test() -> Vec<String> {
    let mut report = Vec::new();
    if fs::is_dir(DIR) {
        let _ = fs::remove_dir_all(DIR);
    }
    macro_rules! step {
        ($name:literal, $run:expr) => {
            match $run.await {
                Ok(()) => report.push(format!("ok      {}", $name)),
                Err(e) => report.push(format!("FAILED  {}: {e}", $name)),
            }
        };
    }
    step!("names and folders", names_and_folders());
    step!("reading and writing bytes", bytes());
    step!("renaming files and folders", renames());
    step!("files that are open", open_files());
    step!("loops give way to the event loop", loops_give_way());
    step!("removing", removal());
    if fs::is_dir(DIR) {
        let _ = fs::remove_dir_all(DIR);
        fs::settle().await;
    }
    report
}
