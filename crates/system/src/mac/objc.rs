//! Objective-C's runtime: messages, classes, strings, and references.
//!
//! Every call into Apple's frameworks goes through [`msg!`] or a function declared here, with the types
//! that Apple's headers give it. On Apple silicon `objc_msgSend` takes its arguments as the method
//! itself does, so a message is a call through a pointer of the method's type.

use core::ffi::{c_char, c_void, CStr};
use core::sync::atomic::{AtomicPtr, Ordering};

pub enum Object {}
/// An object, a class, or nil.
pub type Id = *mut Object;
pub type Sel = *const c_void;
pub const NIL: Id = core::ptr::null_mut();

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_msgSend();
    fn objc_msgSendSuper();
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(class: Id);
    fn class_addMethod(class: Id, selector: Sel, method: unsafe extern "C" fn(), types: *const c_char) -> bool;
    fn class_addProtocol(class: Id, protocol: Id) -> bool;
    fn objc_getProtocol(name: *const c_char) -> Id;
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    fn objc_retain(object: Id) -> Id;
    fn objc_release(object: Id);
}

/// The types that a message may carry. An `i32` is not among them, so that a bare number, which Rust
/// takes for one, is an error and never half of an `NSUInteger`.
pub trait Arg: Copy {}
macro_rules! args { ($($t:ty),*) => { $(impl Arg for $t {})* } }
args!(bool, u8, i16, u16, u32, u64, usize, isize, f32, f64, Point, Size, Rect, NsRange, MtlOrigin, MtlSize, MtlClearColor);
impl<T> Arg for *mut T {}
impl<T> Arg for *const T {}
pub fn arg<T: Arg>(value: T) -> T {
    value
}

/// A selector, looked up once.
macro_rules! sel {
    ($name:literal) => {{
        static CACHE: core::sync::atomic::AtomicPtr<core::ffi::c_void> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
        $crate::host::objc::selector(&CACHE, concat!($name, "\0"))
    }};
}

/// A class, looked up once.
macro_rules! class {
    ($name:literal) => {{
        static CACHE: core::sync::atomic::AtomicPtr<core::ffi::c_void> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
        $crate::host::objc::class(&CACHE, concat!($name, "\0"))
    }};
}

/// `msg![object, "method:with:", a, b; Result]`. A message to nil returns zeros.
macro_rules! msg {
    (@any $a:expr) => { _ };
    ($object:expr, $name:literal $(, $a:expr)* ; $result:ty) => {{
        let (object, selector) = ($object, sel!($name));
        // SAFETY: the method named here takes these types and returns this one, by Apple's headers, and
        // the object is alive: the caller owns it, or the framework lent it for this turn.
        #[allow(unused_unsafe)]
        unsafe {
            let send: unsafe extern "C" fn($crate::host::objc::Id, $crate::host::objc::Sel $(, msg!(@any $a))*) -> $result =
                core::mem::transmute($crate::host::objc::objc_msgSend as unsafe extern "C" fn());
            send(object, selector $(, $crate::host::objc::arg($a))*)
        }
    }};
    ($object:expr, $name:literal $(, $a:expr)*) => { msg![$object, $name $(, $a)* ; ()] };
}

pub fn selector(cache: &AtomicPtr<c_void>, name: &'static str) -> Sel {
    let found = cache.load(Ordering::Relaxed);
    if !found.is_null() {
        return found;
    }
    // SAFETY: `name` ends in a NUL.
    let found = unsafe { sel_registerName(name.as_ptr().cast()) };
    cache.store(found.cast_mut(), Ordering::Relaxed);
    found
}

pub fn class(cache: &AtomicPtr<c_void>, name: &'static str) -> Id {
    let found = cache.load(Ordering::Relaxed);
    if !found.is_null() {
        return found.cast();
    }
    // SAFETY: `name` ends in a NUL.
    let found = unsafe { objc_getClass(name.as_ptr().cast()) };
    assert!(!found.is_null(), "no class {name}");
    cache.store(found.cast(), Ordering::Relaxed);
    found
}

/// Call the method that `superclass` has where a class of ours has another: one that takes an object
/// and returns nothing.
pub fn super_method(object: Id, superclass: Id, selector: Sel, argument: Id) {
    #[repr(C)]
    struct Super {
        receiver: Id,
        class: Id,
    }
    let to = Super { receiver: object, class: superclass };
    // SAFETY: the type of the method, after the two words that `objc_msgSendSuper` takes first.
    unsafe {
        let send: unsafe extern "C" fn(*const Super, Sel, Id) = core::mem::transmute(objc_msgSendSuper as unsafe extern "C" fn());
        send(&to, selector, argument);
    }
}

/// A reference that is counted: one is given up when this value goes.
pub struct Own(Id);
// SAFETY: the count is atomic. Which thread may call an object is the framework's rule for its class:
// Metal's may be called from any, and AppKit's stay on the main thread, where `window` keeps them.
unsafe impl Send for Own {}
unsafe impl Sync for Own {}
impl Own {
    /// A reference that the caller was given: by `new`, `alloc`, `copy`, or `Create`.
    pub fn given(object: Id) -> Option<Self> {
        (!object.is_null()).then_some(Self(object))
    }
    /// A further reference to an object that somebody else holds.
    pub fn share(object: Id) -> Option<Self> {
        if object.is_null() {
            return None;
        }
        // SAFETY: the object is alive.
        unsafe { objc_retain(object) };
        Some(Self(object))
    }
    pub fn id(&self) -> Id {
        self.0
    }
}
impl Clone for Own {
    fn clone(&self) -> Self {
        // SAFETY: this value holds a reference, so the object is alive.
        unsafe { objc_retain(self.0) };
        Self(self.0)
    }
}
impl Drop for Own {
    fn drop(&mut self) {
        // SAFETY: this value's own reference.
        unsafe { objc_release(self.0) };
    }
}

/// Run `f` and let go of what the frameworks lent meanwhile. `f` may not leave for the other stack
/// (`turns`), since pools nest by thread.
pub fn pool<R>(f: impl FnOnce() -> R) -> R {
    struct Pool(*mut c_void);
    impl Drop for Pool {
        fn drop(&mut self) {
            // SAFETY: the pool pushed below, on this thread, with those pushed since popped already.
            unsafe { objc_autoreleasePoolPop(self.0) };
        }
    }
    // SAFETY: popped by the guard.
    let _pool = Pool(unsafe { objc_autoreleasePoolPush() });
    f()
}

/// An `NSString`, lent until the pool ends.
pub fn string(text: &str) -> Id {
    const UTF8: usize = 4;
    let new = msg![class!("NSString"), "alloc"; Id];
    let new = msg![new, "initWithBytes:length:encoding:", text.as_ptr(), text.len(), UTF8; Id];
    msg![new, "autorelease"; Id]
}

/// An `NSString`'s text.
pub fn text(string: Id) -> String {
    let chars = msg![string, "UTF8String"; *const c_char];
    if chars.is_null() {
        return String::new();
    }
    // SAFETY: a C string that lives as long as the pool.
    unsafe { CStr::from_ptr(chars) }.to_string_lossy().into_owned()
}

/// The bytes of an `NSData`.
pub fn data(object: Id) -> Vec<u8> {
    let (bytes, len) = (msg![object, "bytes"; *const u8], msg![object, "length"; usize]);
    if bytes.is_null() || len == 0 {
        return Vec::new();
    }
    // SAFETY: the object holds that many bytes there.
    unsafe { core::slice::from_raw_parts(bytes, len) }.to_vec()
}

/// An `NSData` with a copy of `bytes`, lent until the pool ends.
pub fn to_data(bytes: &[u8]) -> Id {
    msg![class!("NSData"), "dataWithBytes:length:", bytes.as_ptr(), bytes.len(); Id]
}

/// The objects of an `NSArray`.
pub fn array(object: Id) -> impl Iterator<Item = Id> {
    let count = msg![object, "count"; usize];
    (0..count).map(move |i| msg![object, "objectAtIndex:", i; Id])
}

/// An `NSArray`, lent until the pool ends.
pub fn to_array(objects: &[Id]) -> Id {
    msg![class!("NSArray"), "arrayWithObjects:count:", objects.as_ptr(), objects.len(); Id]
}

/// A class of our own.
pub struct ClassBuilder(Id);
impl ClassBuilder {
    /// `name` ends in a NUL.
    pub fn new(name: &'static CStr, superclass: Id) -> Self {
        // SAFETY: a superclass of the frameworks, and a name that nobody else uses.
        let class = unsafe { objc_allocateClassPair(superclass, name.as_ptr(), 0) };
        assert!(!class.is_null(), "class {name:?} exists already");
        Self(class)
    }
    pub fn protocol(self, name: &'static CStr) -> Self {
        // SAFETY: a registered protocol, or nil, which adds nothing.
        unsafe {
            let protocol = objc_getProtocol(name.as_ptr());
            if !protocol.is_null() {
                class_addProtocol(self.0, protocol);
            }
        }
        self
    }
    /// # Safety
    /// `method` takes the object, the selector, and the arguments that `types` and the framework's
    /// header give the method, and returns its result.
    pub unsafe fn method(self, selector: Sel, method: unsafe extern "C" fn(), types: &'static CStr) -> Self {
        // SAFETY: the caller's promise.
        unsafe { class_addMethod(self.0, selector, method, types.as_ptr()) };
        self
    }
    pub fn register(self) -> Id {
        // SAFETY: made by `new`, and registered once.
        unsafe { objc_registerClassPair(self.0) };
        self.0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}
impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { origin: Point { x, y }, size: Size { width, height } }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NsRange {
    pub location: usize,
    pub length: usize,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MtlOrigin {
    pub x: usize,
    pub y: usize,
    pub z: usize,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MtlSize {
    pub width: usize,
    pub height: usize,
    pub depth: usize,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MtlClearColor {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}
