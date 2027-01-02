//! Should anything in the reading of a font panic, what was asked for is missing, and the program goes on. In a program of its
//! own, as others count the panics.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use libshape::path::{Outlines, Path};
use libshape::{Face, Plan, Script};

/// Bytes that are gone at some time, as those of a file on a disk that was taken out.
struct Gone(Vec<u8>, Arc<AtomicBool>);
impl AsRef<[u8]> for Gone {
    fn as_ref(&self) -> &[u8] {
        assert!(!self.1.load(Relaxed), "gone");
        &self.0
    }
}

#[test]
fn a_panic_costs_what_was_asked_for_and_not_the_program() {
    std::panic::set_hook(Box::new(|_| {}));
    let gone = Arc::new(AtomicBool::new(false));
    let data = Arc::new(Gone(include_bytes!("../../../fonts/DejaVuSans.ttf").to_vec(), gone.clone()));
    let face = Face::over(data.clone(), 0).unwrap();
    let latin = Script::named(b"Latn").unwrap();
    let plan = Plan::new(&face, latin, None, false, &[]);
    let shape = |plan: &Plan| { let mut out = Vec::new(); plan.shape("fine né", &mut out); out };
    let before = shape(&plan);
    gone.store(true, Relaxed);
    assert!(Face::over(data, 0).is_err());
    let mut path = Path::new();
    path.move_to(1.0, 2.0);
    assert!(face.outline(40, &mut path).is_err() && path.steps.len() == 1);
    assert!(face.bounds(40).is_none() && face.color(40, 20.0, [0; 4]).is_none());
    for plan in [&plan, &Plan::new(&face, latin, None, false, &[])] {
        // A box for each character.
        let boxes = shape(plan);
        assert_eq!(boxes.iter().map(|g| (g.id, g.cluster)).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6].map(|i| (0, i)));
        assert!(boxes.iter().all(|g| g.advance > 0.0));
    }
    gone.store(false, Relaxed);
    assert_eq!(shape(&plan), before);
}
