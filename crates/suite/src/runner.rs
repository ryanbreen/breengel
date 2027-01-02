//! Runs the cases, each in a process of its own, so that a crash or an endless loop is one case's failure.

use crate::*;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

/// The cases that only Breenix can answer, one to a line: kind, name, and why.
const LEFT_OUT: &str = include_str!("../left-out.txt");
const LIMIT: Duration = Duration::from_secs(180);

fn cases() -> impl Iterator<Item = (&'static str, &'static Case)> {
    KINDS.iter().flat_map(|(kind, _, parts)| parts.iter().flat_map(|part| part.iter()).map(move |case| (*kind, case)))
}

fn left_out() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    LEFT_OUT.lines().filter_map(|line| {
        let (name, why) = line.split_once(": ")?;
        let (kind, name) = name.split_once('/')?;
        Some((kind, name, why))
    })
}

pub(crate) fn main() -> ExitCode {
    let (mut wanted, mut pictures, mut one) = (Vec::new(), None, None);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--one" => one = arguments.next(),
            "--pictures" => pictures = arguments.next(),
            "--left-out" => {
                left_out().for_each(|(kind, name, why)| println!("{kind}/{name}: {why}"));
                return ExitCode::SUCCESS;
            }
            option if option.starts_with('-') => {
                eprintln!("breengel-suite [--pictures FOLDER] [--left-out] [KIND | KIND/NAME]...");
                return ExitCode::from(2);
            }
            _ => wanted.push(argument),
        }
    }
    if let Some(name) = one {
        return run_one(&name, pictures.as_deref());
    }
    let chosen: Vec<_> = cases()
        .filter(|(kind, case)| wanted.is_empty() || wanted.iter().any(|w| w == kind || w.split_once('/') == Some((kind, case.id))))
        .collect();
    if chosen.is_empty() {
        eprintln!("no case has that name");
        return ExitCode::from(2);
    }
    println!("{}", breengel_system::gpu::context_create_for(0).map_or_else(outcome, |_| breengel_system::gpu::about().0));
    let mut passed = std::collections::HashMap::<&str, usize>::new();
    for (kind, case) in &chosen {
        let began = Instant::now();
        let result = in_a_process(&format!("{kind}/{}", case.id), pictures.as_deref());
        let took = began.elapsed().as_millis();
        match result {
            Ok(()) => {
                *passed.entry(kind).or_default() += 1;
                println!("pass  {kind}/{}  {took} ms", case.id);
            }
            Err(why) => println!("FAIL  {kind}/{}  {took} ms\n      {}\n      {why}", case.id, case.title),
        }
    }
    println!("\n{:<12} {:>6} {:>6} {:>9}   what", "kind", "run", "pass", "left out");
    let mut sums = [0; 3];
    for (kind, what) in KINDS.iter().map(|(kind, what, _)| (*kind, *what)).chain(ELSEWHERE.iter().copied()) {
        let row = [
            chosen.iter().filter(|(k, _)| *k == kind).count(),
            passed.get(kind).copied().unwrap_or(0),
            if wanted.is_empty() { left_out().filter(|(k, ..)| *k == kind).count() } else { 0 },
        ];
        if row != [0; 3] {
            println!("{kind:<12} {:>6} {:>6} {:>9}   {what}", row[0], row[1], row[2]);
        }
        sums.iter_mut().zip(row).for_each(|(sum, n)| *sum += n);
    }
    println!("{:<12} {:>6} {:>6} {:>9}", "all", sums[0], sums[1], sums[2]);
    if sums[0] == sums[1] { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The kinds of the contract that have no case here.
const ELSEWHERE: &[(&str, &str)] = &[
    ("windows", "windows, of Breenix's kernel"),
    ("isolation", "what a process may do to another's windows"),
    ("composition", "putting windows together on the screen"),
    ("events", "events from Breenix's window manager"),
    ("scanout", "what the display shows"),
];

fn in_a_process(name: &str, pictures: Option<&str>) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let folder = pictures.iter().flat_map(|folder| ["--pictures", folder]);
    let mut child = Command::new(program).args(["--one", name]).args(folder)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let reader = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            pipe.map(|mut pipe| pipe.read_to_end(&mut text));
            String::from_utf8_lossy(&text).trim().to_string()
        })
    };
    let out = reader(out.map(|pipe| Box::new(pipe) as _));
    let err = reader(err.map(|pipe| Box::new(pipe) as _));
    let began = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if began.elapsed() > LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("it did not end within {} s", LIMIT.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        return Ok(());
    }
    Err(format!("{out}\n{err}\n{status}").trim().replace('\n', "\n      "))
}

fn run_one(name: &str, pictures: Option<&str>) -> ExitCode {
    let Some((_, case)) = cases().find(|(kind, case)| name.split_once('/') == Some((kind, case.id))) else {
        eprintln!("no case is named {name}");
        return ExitCode::from(2);
    };
    let result = std::panic::catch_unwind(case.run).unwrap_or_else(|_| fail("it panicked"));
    let result = match OUT_OF_BOUND.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(why) => result.and(fail(why)),
        None => result,
    };
    if let Some(folder) = pictures {
        if let Err(why) = keep(folder, name) {
            eprintln!("{why}");
            return ExitCode::FAILURE;
        }
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            println!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// Write what the case judged into `folder`, and what it expected beside it where they differ.
fn keep(folder: &str, name: &str) -> Result<(), String> {
    let Some((width, height, actual, expected)) = LAST_JUDGED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return Ok(()) };
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let expected = expected.filter(|e| e.chunks_exact(4).zip(actual.chunks_exact(4)).any(|(e, a)| e[..3] != a[..3]));
    for (pixels, what) in [(Some(actual), ""), (expected, "-expected")] {
        let Some(mut pixels) = pixels else { continue };
        pixels.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
        let image = libimg::png::Image { width: width as u32, height: height as u32, pixels };
        let png = libimg_encode::encode_compact(&image).map_err(|e| format!("{e:?}"))?;
        std::fs::write(format!("{folder}/{}{what}.png", name.replace('/', "-")), png).map_err(|e| e.to_string())?;
    }
    Ok(())
}
