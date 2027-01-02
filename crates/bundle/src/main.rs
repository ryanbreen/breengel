//! Build a BreenGL program, and make a Mac application of it that opens by a double click.
//!
//! `breengel-bundle PACKAGE [--name NAME] [--id ID] [--icon PNG] [--fonts FOLDER] [--opens] [--to FOLDER]`, in the
//! folder of the package's workspace. The fonts of BreenGL go with it, and those of `--fonts`. The icon is a square PNG of 128, 256, 512, or 1024 pixels. With
//! `--opens` files can be dropped on the program's Dock icon. The signature is local: another Mac asks
//! before it opens the program.
//!
//! The application is made whole in a folder of its own, and then takes its place as FOLDER/NAME.app. What stands
//! there is replaced only if it has this command's mark and the same ID. The two change places in one step, so that
//! a whole application is there at every moment. On a disk that cannot do that the old one is set aside first, and if
//! the command is cut off just then, its next run puts the old one back.
#![forbid(unsafe_code)]

use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use breengel_system::folders;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let wanted = Wanted::from(env::args().skip(1))?;
    // Before the time that a build takes.
    wanted.begin()?;
    run(Command::new("cargo").args(["build", "--release", "-p", &wanted.package]))?;
    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fonts");
    wanted.make(&target.join("release").join(&wanted.package), &fonts, &|app, program| {
        run(Command::new("strip").arg(program))?;
        run(Command::new("codesign").args(["--force", "--sign", "-", "--timestamp=none"]).arg(app))
    })?;
    println!("{}", wanted.app().display());
    Ok(())
}

/// What the arguments ask for.
struct Wanted {
    package: String,
    name: String,
    id: String,
    icon: Option<PathBuf>,
    fonts: Option<PathBuf>,
    opens: bool,
    to: PathBuf,
    /// Exchanges two applications in one step, where the disk can do that.
    exchange: fn(&Path, &Path) -> io::Result<()>,
}

/// Finishes an application: its folder, and the program in it.
type Finish<'a> = &'a dyn Fn(&Path, &Path) -> Result<()>;

impl Wanted {
    fn from(mut arguments: impl Iterator<Item = String>) -> Result<Self> {
        let (mut package, mut name, mut id, mut icon, mut fonts, mut opens, mut to) = (None, None, None, None, None, false, PathBuf::from("target/apps"));
        while let Some(argument) = arguments.next() {
            let mut value = || arguments.next().ok_or(format!("{argument} needs a value"));
            match argument.as_str() {
                "--name" => name = Some(value()?),
                "--id" => id = Some(value()?),
                "--icon" => icon = Some(value()?.into()),
                "--fonts" => fonts = Some(value()?.into()),
                "--to" => to = value()?.into(),
                "--opens" => opens = true,
                _ if argument.starts_with('-') || package.is_some() => return Err(format!("unknown argument {argument}").into()),
                _ => package = Some(argument),
            }
        }
        let package = package.ok_or("which package?")?;
        let name = name.unwrap_or_else(|| package.clone());
        let id = id.unwrap_or_else(|| format!("org.breengel.{}", package.replace('_', "-")));
        let of = |text: &str, more: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c));
        if !of(&package, "-_") {
            return Err(format!("{package:?} is not the name of a package").into());
        }
        if !one_name(&name) {
            return Err(format!("{name:?} is not a name: it may not be a path, begin with a dot, or be longer than 200 bytes").into());
        }
        if !of(&id, "-.") {
            return Err(format!("{id:?} is not an identifier: it has letters, digits, hyphens, and dots").into());
        }
        Ok(Self { package, name, id, icon, fonts, opens, to, exchange: folders::exchange })
    }

    fn app(&self) -> PathBuf {
        self.to.join(format!("{}.app", self.name))
    }

    /// Put back what a run that was cut off had set aside, and see that the place may be taken.
    fn begin(&self) -> Result<()> {
        let app = self.app();
        if matches!(fs::symlink_metadata(&app), Err(e) if e.kind() == io::ErrorKind::NotFound) {
            let works = format!(".{}.app.", self.name);
            for entry in fs::read_dir(&self.to).into_iter().flatten().flatten() {
                let old = entry.path().join("old");
                let ours = entry.file_name().to_str().and_then(|name| name.strip_prefix(&works)).is_some_and(|n| n.parse::<u32>().is_ok());
                if ours && old.is_dir() && self.check(&old).is_ok() {
                    fs::rename(&old, &app)?;
                    break;
                }
            }
        }
        self.check(&app)
    }

    /// Whether `app` may be replaced: nothing is there, or what has this command's mark and the same identifier.
    fn check(&self, app: &Path) -> Result<()> {
        match fs::symlink_metadata(app) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", app.display()).into()),
            Ok(found) if found.is_dir() => {
                let plist = fs::read_to_string(app.join("Contents/Info.plist")).unwrap_or_default();
                let marked = value(&plist, MARK).and_then(|mark| mark.split_once(' ')).map(|(id, _version)| id);
                if marked == Some(&self.id) && value(&plist, "CFBundleIdentifier") == Some(&self.id) {
                    return Ok(());
                }
            }
            Ok(_) => {}
        }
        Err(format!("{} is there already, and does not have this command's mark with the identifier {}. Move it away, or \
choose another name or folder", app.display(), self.id).into())
    }

    /// Make the application of `program` in a folder beside its place, and put it there.
    fn make(&self, program: &Path, fonts: &Path, finish: Finish<'_>) -> Result<()> {
        fs::create_dir_all(&self.to)?;
        let work = Work::new(self.to.join(format!(".{}.app.{}", self.name, std::process::id())))?;
        let app = work.0.join(format!("{}.app", self.name));
        let (programs, resources) = (app.join("Contents/MacOS"), app.join("Contents/Resources"));
        fs::create_dir_all(&programs)?;
        fs::create_dir_all(&resources)?;
        let own = programs.join(&self.package);
        copy(program, &own)?;
        copy_folder(fonts, &resources.join("fonts"))?;
        if let Some(fonts) = &self.fonts {
            copy_folder(fonts, &resources.join("fonts"))?;
        }
        if let Some(icon) = &self.icon {
            let png = fs::read(icon).map_err(|e| format!("{}: {e}", icon.display()))?;
            fs::write(resources.join("icon.icns"), icns(&png)?)?;
        }
        fs::write(app.join("Contents/Info.plist"), plist(&self.package, &self.name, &self.id, self.icon.is_some(), self.opens))?;
        finish(&app, &own)?;
        self.put(work, &app)
    }

    /// Put the finished `new` in its place, and take away what was there.
    fn put(&self, work: Work, new: &Path) -> Result<()> {
        let app = self.app();
        self.check(&app)?;
        if (self.exchange)(new, &app).is_err() {
            return self.put_in_steps(work, new);
        }
        // What was there is looked at once more, so that nothing that came there meanwhile is taken away.
        self.check(new).or_else(|refused| match (self.exchange)(new, &app) {
            Ok(()) => Err(refused),
            Err(e) => {
                work.keep();
                Err(format!("{}: {e}. What was there is now {}", app.display(), new.display()).into())
            }
        })
    }

    /// `put` where nothing is, or where the disk cannot exchange the two.
    fn put_in_steps(&self, work: Work, new: &Path) -> Result<()> {
        let (app, old) = (self.app(), work.0.join("old"));
        let was = match fs::rename(&app, &old) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(format!("{}: {e}", app.display()).into()),
        };
        // As in `put`.
        let done = if was { self.check(&old) } else { Ok(()) }.and_then(|()| {
            // A rename would take the place of an empty folder, or of a file.
            match fs::symlink_metadata(&app) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(fs::rename(new, &app)?),
                _ => Err(format!("something else came to {} meanwhile", app.display()).into()),
            }
        });
        if done.is_err() && was {
            if let Err(e) = fs::rename(&old, &app) {
                let kept = work.keep();
                return Err(format!("{}: {e}. What was there is now {}", app.display(), kept.join("old").display()).into());
            }
        }
        done
    }
}

/// The folder in which an application is made. It goes when this value does.
struct Work(PathBuf);
impl Work {
    fn new(path: PathBuf) -> Result<Self> {
        fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(path))
    }
    fn keep(mut self) -> PathBuf {
        core::mem::take(&mut self.0)
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Whether `name` is one name in a folder, and no path. A Mac's Finder shows a colon as a slash.
fn one_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    let one = matches!((parts.next(), parts.next()), (Some(Component::Normal(part)), None) if part == name);
    one && !name.starts_with('.') && name.len() <= 200 && !name.chars().any(|c| matches!(c, '/' | ':') || c.is_control())
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if status.success() { Ok(()) } else { Err(format!("{command:?}: {status}").into()) }
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::copy(from, to).map_err(|e| format!("{}: {e}", from.display()))?;
    Ok(())
}
fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for file in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let file = file?;
        copy(&file.path(), &to.join(file.file_name()))?;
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

/// What an application has in its Info.plist that this command made: its identifier, and this command's version.
const MARK: &str = "BreenGLBundle";

fn plist(program: &str, name: &str, id: &str, icon: bool, opens: bool) -> String {
    let text = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
    let mut keys = String::new();
    let mark = format!("{id} {}", env!("CARGO_PKG_VERSION"));
    for (key, value) in [
        ("CFBundleDevelopmentRegion", "en"), ("CFBundleInfoDictionaryVersion", "6.0"), ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", "0.1.0"), ("CFBundleVersion", "1"), ("LSMinimumSystemVersion", "14.0"),
        ("NSPrincipalClass", "NSApplication"), ("CFBundleExecutable", program), ("CFBundleName", name),
        ("CFBundleDisplayName", name), ("CFBundleIdentifier", id), (MARK, &mark),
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

/// The value that `plist` above wrote for a key. Another program's file may be written otherwise, and
/// then it has none.
fn value<'a>(plist: &'a str, key: &str) -> Option<&'a str> {
    let (_, rest) = plist.split_once(&format!("\n\t<key>{key}</key>\n\t<string>"))?;
    rest.split_once("</string>\n").map(|(value, _)| value)
}

#[cfg(test)]
mod tests;
