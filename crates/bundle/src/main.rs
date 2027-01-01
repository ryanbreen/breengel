//! Build a BreenGL program, and make a Mac application of it that opens by a double click.
//!
//! `breengel-bundle PACKAGE [--name NAME] [--id ID] [--icon PNG] [--fonts FOLDER] [--opens] [--to FOLDER]`, in the
//! folder of the package's workspace. The fonts of BreenGL go with it, and those of `--fonts`. The icon is a square PNG of 128, 256, 512, or 1024 pixels. With
//! `--opens` files can be dropped on the program's Dock icon. The signature is local: another Mac asks
//! before it opens the program.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let mut arguments = env::args().skip(1);
    let (mut package, mut name, mut id, mut icon, mut fonts, mut opens, mut to) = (None, None, None, None, None, false, PathBuf::from("target/apps"));
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} needs a value"));
        match argument.as_str() {
            "--name" => name = Some(value()?),
            "--id" => id = Some(value()?),
            "--icon" => icon = Some(value()?),
            "--fonts" => fonts = Some(value()?),
            "--to" => to = value()?.into(),
            "--opens" => opens = true,
            _ if argument.starts_with('-') || package.is_some() => return Err(format!("unknown argument {argument}").into()),
            _ => package = Some(argument),
        }
    }
    let package = package.ok_or("which package?")?;
    let name = name.unwrap_or_else(|| package.clone());
    let id = id.unwrap_or_else(|| format!("org.breengel.{}", package.replace('_', "-")));

    run(Command::new("cargo").args(["build", "--release", "-p", &package]))?;
    let app = to.join(format!("{name}.app"));
    if app.exists() {
        fs::remove_dir_all(&app)?;
    }
    let (programs, resources) = (app.join("Contents/MacOS"), app.join("Contents/Resources"));
    fs::create_dir_all(&programs)?;
    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    fs::copy(target.join("release").join(&package), programs.join(&package))?;
    run(Command::new("strip").arg(programs.join(&package)))?;
    copy_folder(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fonts"), &resources.join("fonts"))?;
    if let Some(fonts) = fonts {
        copy_folder(Path::new(&fonts), &resources.join("fonts"))?;
    }
    if let Some(icon) = &icon {
        fs::write(resources.join("icon.icns"), icns(&fs::read(icon)?)?)?;
    }
    fs::write(app.join("Contents/Info.plist"), plist(&package, &name, &id, icon.is_some(), opens))?;
    run(Command::new("codesign").args(["--force", "--sign", "-", "--timestamp=none"]).arg(&app))?;
    println!("{}", app.display());
    Ok(())
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if status.success() { Ok(()) } else { Err(format!("{command:?}: {status}").into()) }
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for file in fs::read_dir(from)? {
        let file = file?;
        fs::copy(file.path(), to.join(file.file_name()))?;
    }
    Ok(())
}

/// An icon file with one picture, which the Dock scales.
fn icns(png: &[u8]) -> Result<Vec<u8>> {
    let side = |at: usize| png.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let kind = match (side(16), side(20)) {
        (Some(128), Some(128)) => b"ic07",
        (Some(256), Some(256)) => b"ic08",
        (Some(512), Some(512)) => b"ic09",
        (Some(1024), Some(1024)) => b"ic10",
        _ => return Err("the icon is not a square of 128, 256, 512, or 1024 pixels".into()),
    };
    let length = u32::try_from(png.len())? + 8;
    Ok([b"icns", &(length + 8).to_be_bytes()[..], kind, &length.to_be_bytes(), png].concat())
}

fn plist(program: &str, name: &str, id: &str, icon: bool, opens: bool) -> String {
    let text = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
    let mut keys = String::new();
    for (key, value) in [
        ("CFBundleDevelopmentRegion", "en"), ("CFBundleInfoDictionaryVersion", "6.0"), ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", "0.1.0"), ("CFBundleVersion", "1"), ("LSMinimumSystemVersion", "14.0"),
        ("NSPrincipalClass", "NSApplication"), ("CFBundleExecutable", program), ("CFBundleName", name),
        ("CFBundleDisplayName", name), ("CFBundleIdentifier", id),
    ] {
        keys += &format!("\t<key>{key}</key>\n\t<string>{}</string>\n", text(value));
    }
    if icon {
        keys += "\t<key>CFBundleIconFile</key>\n\t<string>icon</string>\n";
    }
    if opens {
        keys += "\t<key>CFBundleDocumentTypes</key>\n\t<array>\n\t\t<dict>\n\t\t\t<key>CFBundleTypeName</key>\n\t\t\t<string>File</string>\n\
\t\t\t<key>CFBundleTypeRole</key>\n\t\t\t<string>Viewer</string>\n\t\t\t<key>LSHandlerRank</key>\n\t\t\t<string>None</string>\n\
\t\t\t<key>LSItemContentTypes</key>\n\t\t\t<array>\n\t\t\t\t<string>public.data</string>\n\t\t\t</array>\n\t\t</dict>\n\t</array>\n";
    }
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n{keys}\t<key>NSHighResolutionCapable</key>\n\t<true/>\n</dict>\n</plist>\n")
}
