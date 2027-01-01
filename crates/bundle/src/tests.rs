use super::*;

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
        wanted.make(&self.0.join("program"), &self.0.join("fonts"), &|_, _| Ok(()))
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
        "The Tool.app/Contents/Resources", "The Tool.app/Contents/Resources/fonts", "The Tool.app/Contents/Resources/fonts/a.ttf"]);
    assert_eq!(files[4].1, "newer");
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
    // Another program's, with the same identifier; then one of this command with another identifier.
    fs::create_dir_all(app.join("Contents")).unwrap();
    refused("a folder");
    fs::write(app.join("Contents/Info.plist"), plist("tool", "x", "org.example.tool", false, false).replace(MARK, "Other")).unwrap();
    refused("no mark");
    fs::write(app.join("Contents/Info.plist"), plist("tool", "x", "org.example.other", false, false)).unwrap();
    refused("another identifier");
    // A name cannot bring the mark with it.
    let name = format!("</string>\n\t<key>{MARK}</key>\n\t<string>1</string>\n");
    fs::write(app.join("Contents/Info.plist"), plist("tool", &name, "org.example.tool", false, false).replace(&format!("<key>{MARK}</key>\n\t<string>1"), "")).unwrap();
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
    let fine: Finish<'_> = &|_, _| Ok(());
    let fails: [(&str, Vec<String>, PathBuf, PathBuf, Finish<'_>); 7] = [
        ("no program", vec![], place.0.join("none"), fonts.clone(), fine),
        ("no fonts", vec![], program.clone(), place.0.join("none"), fine),
        ("none of the program's own", vec!["--fonts".into(), path("none")], program.clone(), fonts.clone(), fine),
        ("no icon", vec!["--icon".into(), path("none")], program.clone(), fonts.clone(), fine),
        ("a bad icon", vec!["--icon".into(), path("program")], program.clone(), fonts.clone(), fine),
        ("no signature", vec![], program.clone(), fonts.clone(), &|_, _| Err("not signed".into())),
        // The last step: what was made is gone when it is to be put in place.
        ("no rename", vec![], program.clone(), fonts.clone(), &|app, _| Ok(fs::remove_dir_all(app)?)),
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
    let wanted = place.wanted(&[]);
    let app = wanted.app();
    let came = wanted.make(&place.0.join("program"), &place.0.join("fonts"), &|_, _| {
        fs::create_dir(&app)?;
        Ok(fs::write(app.join("theirs"), "theirs")?)
    });
    assert!(came.is_err());
    assert_eq!(place.files(), [("The Tool.app".into(), "folder".into()), ("The Tool.app/theirs".to_string(), "theirs".to_string())]);
}
