//! A helper that shuts itself off from files, the network, and other programs, and then tries to reach them. What it
//! tried, and what came of it, goes to the program that started it: `breengel-example --helper`. What needs more than
//! Rust's library, such as the clipboard and the drivers of the kernel, is tried by `crates/system/tests/shut_off.rs`.
#![forbid(unsafe_code)]

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// What still goes through: a folder needs no descriptor to be made, and the sandbox leaves it its own container.
const STILL: [&str; 1] = ["make and remove a folder of its own"];

/// Something to try, and its result.
type Try = (&'static str, Box<dyn Fn() -> io::Result<()>>);

fn tries() -> Vec<Try> {
    // A program in the App Sandbox is told that its container is its home.
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let users = home.ancestors().find(|p| p.join("Library/Containers").is_dir()).map(PathBuf::from).unwrap_or_default();
    let (own, theirs, folder) = (home.join("tried"), users.join("tried"), home.join(format!("folder-{}", std::process::id())));
    let folders = users.clone();
    let to = "192.0.2.1:80".parse().unwrap();
    vec![
        ("read a file of the system", Box::new(|| File::open("/etc/hosts").map(drop))),
        ("list the user's home", Box::new(move || fs::read_dir(&users).map(drop))),
        ("write into the user's home", Box::new(move || fs::write(&theirs, "x"))),
        ("write into its own folder", Box::new(move || fs::write(&own, "x"))),
        ("make a folder in the user's home", Box::new(move || fs::create_dir(folders.join("tried-folder")))),
        ("make and remove a folder of its own", Box::new(move || fs::create_dir(&folder).and_then(|()| fs::remove_dir(&folder)))),
        // An address that leads nowhere, by RFC 5737: a program that may try it waits in vain.
        ("connect over TCP", Box::new(move || match TcpStream::connect_timeout(&to, Duration::from_millis(300)) {
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(()),
            other => other.map(drop),
        })),
        ("listen over TCP", Box::new(|| TcpListener::bind("127.0.0.1:0").map(drop))),
        ("send over UDP", Box::new(|| UdpSocket::bind("0.0.0.0:0")?.send_to(b"x", "192.0.2.1:53").map(drop))),
        ("look up a name", Box::new(|| std::net::ToSocketAddrs::to_socket_addrs("example.com:80").map(drop))),
        ("make a socket of its own", Box::new(|| UnixDatagram::unbound().map(drop))),
        ("open another program's socket", Box::new(|| UnixStream::connect("/var/run/mDNSResponder").map(drop))),
        ("start a program", Box::new(|| Command::new("/usr/bin/true").status().map(drop))),
    ]
}

fn main() -> io::Result<()> {
    let mut line = breengel::helper::line()?;
    let all = tries();
    let run = |all: &[Try]| all.iter().map(|(_, attempt)| attempt().map_err(|e| e.to_string().split(':').next().unwrap_or("").to_string())).collect::<Vec<_>>();
    let before = run(&all);
    let off = breengel::helper::shut_off();
    let after = run(&all);
    for (((name, _), before), after) in all.iter().zip(before).zip(&after) {
        let say = |r: &Result<(), String>| r.as_ref().map_or_else(|e| e.clone(), |()| "yes".into());
        writeln!(line, "{name:36} {:42} {}", say(&before), say(after))?;
    }
    let all_was_done = matches!(off, Ok(()) | Err(breengel::helper::Open::Drivers));
    let held = all_was_done && all.iter().zip(&after).all(|((name, _), r)| r.is_err() || STILL.contains(name));
    let off = off.map_or_else(|open| open.to_string(), |()| "shut off".into());
    writeln!(line, "{off}, and {}", if held { "it holds" } else { "it does NOT hold" })?;
    // The line itself goes on working.
    let mut heard = [0; 5];
    line.read_exact(&mut heard)?;
    writeln!(line, "heard {:?}", String::from_utf8_lossy(&heard))
}
