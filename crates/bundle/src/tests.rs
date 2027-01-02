use super::*;

/// How the mark of `org.example.tool` is written.
const MARKED: &str = concat!("<string>org.example.tool ", env!("CARGO_PKG_VERSION"));

/// A folder for one test, with a program, a font, and a good icon in it.
struct Place(PathBuf);
impl Place {
    fn new(name: &str) -> Self {
        let place = env::temp_dir().join(format!("breengel-bundle-{}-{name}", std::process::id()));
        for folder in ["fonts", "apps"] {
            fs::create_dir_all(place.join(folder)).unwrap();
        }
        fs::write(place.join("program"), "new").unwrap();
        fs::write(place.join("fonts/a.ttf"), "font").unwrap();
        let mut png = vec![0; 64];
        (png[18], png[22]) = (1, 1);
        fs::write(place.join("icon.png"), png).unwrap();
        Self(place)
    }
    fn wanted(&self, more: &[&str]) -> Wanted {
        let to = self.0.join("apps");
        let arguments = ["tool", "--name", "The Tool", "--to", to.to_str().unwrap()];
        Wanted::from(arguments.iter().chain(more).map(|s| s.to_string())).unwrap()
    }
    fn make(&self, wanted: &Wanted) -> Result<()> {
        wanted.begin()?;
        wanted.make(&self.0.join("program"), &self.0.join("fonts"), &|_, _, _| Ok(()))
    }
    /// Every file below the folder of applications, with what is in it.
    fn files(&self) -> Vec<(String, String)> {
        fn walk(at: &Path, from: &Path, out: &mut Vec<(String, String)>) {
            for entry in fs::read_dir(at).unwrap().map(|e| e.unwrap()) {
                let name = entry.path().strip_prefix(from).unwrap().display().to_string();
                if entry.file_type().unwrap().is_dir() {
                    out.push((name, "folder".into()));
                    walk(&entry.path(), from, out);
                } else {
                    out.push((name, String::from_utf8_lossy(&fs::read(entry.path()).unwrap_or_default()).into()));
                }
            }
        }
        let (from, mut out) = (self.0.join("apps"), Vec::new());
        walk(&from, &from, &mut out);
        out.sort();
        out
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_name_is_one_name() {
    let of = |arguments: &[&str]| Wanted::from(arguments.iter().map(|s| s.to_string())).err().map(|e| e.to_string());
    for name in ["Tool", "My Tool 2", "a.b", "Über & <co>"] {
        assert_eq!(of(&["tool", "--name", name]), None, "{name}");
    }
    let long = "a".repeat(201);
    for name in ["", ".", "..", "../Other", "../../Applications/Other", "/Applications/Other", "a/b", "a/", "./a", ".hidden", "a:b", "a\nb", "a\0b", &long] {
        assert!(of(&["tool", "--name", name]).is_some(), "{name:?}");
    }
    for package in ["", "..", "../tool", "a/b", "a b"] {
        assert!(of(&[package]).is_some(), "{package:?}");
    }
    for id in ["", "a b", "a/b", "a</string>"] {
        assert!(of(&["tool", "--id", id]).is_some(), "{id:?}");
    }
}

#[test]
fn its_own_application_is_replaced_whole() {
    let place = Place::new("own");
    let wanted = place.wanted(&["--id", "org.example.tool"]);
    place.make(&wanted).unwrap();
    fs::write(wanted.app().join("Contents/left"), "over").unwrap();
    fs::write(place.0.join("program"), "newer").unwrap();
    place.make(&place.wanted(&["--id", "org.example.tool", "--opens"])).unwrap();
    let files = place.files();
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["The Tool.app", "The Tool.app/Contents", "The Tool.app/Contents/Info.plist", "The Tool.app/Contents/MacOS", "The Tool.app/Contents/MacOS/tool",
        "The Tool.app/Contents/Resources", "The Tool.app/Contents/Resources/LICENSE-UNICODE", "The Tool.app/Contents/Resources/fonts", "The Tool.app/Contents/Resources/fonts/a.ttf"]);
    assert_eq!(files[4].1, "newer");
}

/// A disk that cannot exchange two names.
fn cannot(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[test]
fn the_two_change_places_in_one_step() {
    let place = Place::new("swap");
    let mut wanted = place.wanted(&[]);
    place.make(&wanted).unwrap();
    fs::write(place.0.join("program"), "newer").unwrap();
    // At the exchange each of the two is whole under its name, and right after it too.
    wanted.exchange = |new, app| {
        let program = |at: &Path| fs::read_to_string(at.join("Contents/MacOS/tool")).unwrap();
        assert_eq!((program(new), program(app)), ("newer".into(), "new".into()));
        folders::exchange(new, app)?;
        assert_eq!((program(new), program(app)), ("new".into(), "newer".into()));
        Ok(())
    };
    place.make(&wanted).unwrap();
    assert_eq!(fs::read_to_string(wanted.app().join("Contents/MacOS/tool")).unwrap(), "newer");
    assert_eq!(place.files().iter().filter(|(name, _)| !name.contains('/')).count(), 1);
}

#[test]
fn a_run_that_was_cut_off_is_made_good_by_the_next() {
    let place = Place::new("cut");
    let mut wanted = place.wanted(&[]);
    wanted.exchange = cannot;
    place.make(&wanted).unwrap();
    fs::write(place.0.join("program"), "newer").unwrap();
    place.make(&wanted).unwrap();
    let whole = place.files();
    assert_eq!(whole.iter().filter(|(_, text)| text == "newer").count(), 1);
    // Cut off between its two steps: the old one is set aside, and nothing is in its place.
    let work = place.0.join("apps/.The Tool.app.17");
    fs::create_dir(&work).unwrap();
    fs::rename(wanted.app(), work.join("old")).unwrap();
    // One that was set aside under another identifier is not put there.
    assert!(place.wanted(&["--id", "org.example.other"]).begin().is_ok());
    assert!(!wanted.app().exists());
    // The next run fails, and the old one is there again all the same.
    fs::remove_file(place.0.join("program")).unwrap();
    assert!(place.make(&wanted).is_err());
    fs::remove_dir(&work).unwrap();
    assert_eq!(place.files(), whole);
}

#[test]
fn what_it_did_not_make_stays() {
    let place = Place::new("foreign");
    let wanted = place.wanted(&["--id", "org.example.tool"]);
    let app = wanted.app();
    let refused = |what: &str| {
        let before = place.files();
        let said = place.make(&wanted).unwrap_err().to_string();
        assert!(said.contains("is there already"), "{what}: {said}");
        assert!(wanted.check(&app).is_err(), "{what}");
        assert_eq!(place.files(), before, "{what}");
    };
    // Another program's, with the same identifier; then some of this command with another identifier.
    fs::create_dir_all(app.join("Contents")).unwrap();
    refused("a folder");
    fs::write(app.join("Contents/Info.plist"), plist("tool", "x", "org.example.tool", "").replace(MARK, "Other")).unwrap();
    refused("no mark");
    fs::write(app.join("Contents/Info.plist"), plist("tool", "x", "org.example.other", "")).unwrap();
    refused("another identifier");
    fs::write(app.join("Contents/Info.plist"), plist("tool", "x", "org.example.tool", "").replace(MARKED, "<string>org.example.other 0.1.0")).unwrap();
    refused("a mark for another identifier");
    // A name cannot bring the mark with it.
    let name = format!("</string>\n\t<key>{MARK}</key>\n\t{MARKED}</string>\n");
    let text = plist("tool", &name, "org.example.tool", "");
    let (rest, _) = text.rsplit_once(&format!("\t<key>{MARK}")).unwrap();
    fs::write(app.join("Contents/Info.plist"), rest).unwrap();
    refused("a mark in a name");
    fs::remove_dir_all(&app).unwrap();
    fs::write(&app, "a file").unwrap();
    refused("a file");
    fs::remove_file(&app).unwrap();
    // A link to one of its own is not one.
    let other = place.wanted(&["--id", "org.example.tool", "--name", "Linked"]);
    place.make(&other).unwrap();
    std::os::unix::fs::symlink(other.app(), &app).unwrap();
    refused("a link");
}

#[test]
fn whatever_fails_the_old_one_stays() {
    let place = Place::new("fails");
    let wanted = place.wanted(&[]);
    place.make(&wanted).unwrap();
    fs::write(place.0.join("program"), "newer").unwrap();
    let before = place.files();
    let (program, fonts) = (place.0.join("program"), place.0.join("fonts"));
    let path = |name: &str| place.0.join(name).display().to_string();
    let fine: Finish<'_> = &|_, _, _| Ok(());
    let fails: [(&str, Vec<String>, PathBuf, PathBuf, Finish<'_>); 7] = [
        ("no program", vec![], place.0.join("none"), fonts.clone(), fine),
        ("no fonts", vec![], program.clone(), place.0.join("none"), fine),
        ("none of the program's own", vec!["--fonts".into(), path("none")], program.clone(), fonts.clone(), fine),
        ("no icon", vec!["--icon".into(), path("none")], program.clone(), fonts.clone(), fine),
        ("a bad icon", vec!["--icon".into(), path("program")], program.clone(), fonts.clone(), fine),
        ("no signature", vec![], program.clone(), fonts.clone(), &|_, _, _| Err("not signed".into())),
        // The last step: what was made is gone when it is to be put in place.
        ("no rename", vec![], program.clone(), fonts.clone(), &|app, _, _| Ok(fs::remove_dir_all(app)?)),
    ];
    for (what, more, program, fonts, finish) in fails {
        let wanted = place.wanted(&more.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(wanted.make(&program, &fonts, finish).is_err(), "{what}");
        assert_eq!(place.files(), before, "{what}");
    }
    place.make(&place.wanted(&["--icon", &path("icon.png")])).unwrap();
    assert_ne!(place.files(), before);
}

#[test]
fn what_comes_there_meanwhile_stays() {
    let place = Place::new("meanwhile");
    let mut wanted = place.wanted(&[]);
    let app = wanted.app();
    let came = wanted.make(&place.0.join("program"), &place.0.join("fonts"), &|_, _, _| {
        fs::create_dir(&app)?;
        Ok(fs::write(app.join("theirs"), "theirs")?)
    });
    assert!(came.is_err());
    let theirs = [("The Tool.app".into(), "folder".into()), ("The Tool.app/theirs".to_string(), "theirs".to_string())];
    assert_eq!(place.files(), theirs);
    // It came at the last moment, after the look at what is there.
    fs::remove_dir_all(wanted.app()).unwrap();
    place.make(&wanted).unwrap();
    wanted.exchange = |new, app| {
        if new.join("Contents").exists() {
            fs::remove_dir_all(app)?;
            fs::create_dir(app)?;
            fs::write(app.join("theirs"), "theirs")?;
        }
        folders::exchange(new, app)
    };
    assert!(place.make(&wanted).is_err());
    assert_eq!(place.files(), theirs);
}

#[test]
fn a_helper_goes_in_with_the_sandbox_and_before_the_rest() {
    let place = Place::new("helper");
    fs::write(place.0.join("reader"), "helper").unwrap();
    let wanted = place.wanted(&["--id", "org.example.tool", "--helper", "reader"]);
    let signed = std::cell::RefCell::new(Vec::new());
    wanted.make(&place.0.join("program"), &place.0.join("fonts"), &|app, program, rights| {
        let rights = rights.map(|r| fs::read_to_string(r).unwrap().matches("<key>").count());
        signed.borrow_mut().push((app.file_name().unwrap().to_owned(), fs::read_to_string(program).unwrap(), rights));
        Ok(())
    }).unwrap();
    assert_eq!(*signed.borrow(), [("reader.app".into(), "helper".into(), Some(1)), ("The Tool.app".into(), "new".into(), None)]);
    let plist = fs::read_to_string(wanted.app().join("Contents/Helpers/reader.app/Contents/Info.plist")).unwrap();
    assert_eq!(value(&plist, "CFBundleIdentifier"), Some("org.example.tool.reader"));
    assert!(plist.contains("LSBackgroundOnly"));
}

#[test]
fn what_the_system_may_hand_over() {
    let place = Place::new("hand");
    let of = |more: &[&str]| place.wanted(more).more();
    assert_eq!(of(&[]), "");
    let all = of(&["--html", "--opens", "--schemes", "http,https"]);
    for text in ["public.html", "public.xhtml", "public.data", "<string>http</string>", "<string>https</string>"] {
        assert_eq!(all.matches(text).count(), 1, "{text}");
    }
    for wrong in ["", "http,", "1x", "a b", "a<b"] {
        assert!(Wanted::from(["tool", "--schemes", wrong].iter().map(|s| s.to_string())).is_err(), "{wrong:?}");
    }
}
