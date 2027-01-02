//! A page that several processes map, with one writer: a sequence word, and then a document.

use core::marker::PhantomData;
use core::sync::atomic::{AtomicU64, AtomicU8, Ordering};

/// What a page carries.
pub trait Document: Sized {
    /// Write it to the front of `page`, and say how many bytes it took, its final NUL included.
    fn write_to(&self, page: &mut [u8]) -> Result<usize, String>;
    fn read_from(bytes: &[u8]) -> Result<Self, String>;
}

pub struct Page<'a, D> {
    sequence: &'a AtomicU64,
    bytes: &'a [AtomicU8],
    document: PhantomData<D>,
}

impl<'a, D: Document> Page<'a, D> {
    /// Borrow a mapping.
    ///
    /// # Safety
    /// It stays readable for `'a`, is shared memory, and every process uses it through this type. The
    /// sequence is in its first eight bytes, aligned to eight, and begins at 0.
    pub unsafe fn from_mapping(addr: *mut u8, len: usize) -> Result<Self, String> {
        if addr.is_null() || addr as usize % 8 != 0 || len <= 8 || len > isize::MAX as usize {
            return Err("invalid tree mapping".into());
        }
        // SAFETY: the caller's promise; both types are atomics, which may change under a reference.
        Ok(unsafe {
            Self { sequence: &*addr.cast::<AtomicU64>(), bytes: core::slice::from_raw_parts(addr.add(8).cast::<AtomicU8>(), len - 8), document: PhantomData }
        })
    }

    /// Publish one document. After an error the one before is still there.
    ///
    /// # Safety
    /// The mapping is writable, and the caller is its one writer.
    pub unsafe fn publish(&self, document: &D) -> Result<(), String> {
        let sequence = self.sequence.load(Ordering::SeqCst);
        if sequence & 1 != 0 { return Err("tree writer already active".into()); }
        let next = sequence.checked_add(2).ok_or("tree sequence exhausted")?;
        let mut bytes = vec![0; self.bytes.len()];
        let used = document.write_to(&mut bytes)?;
        self.sequence.store(next - 1, Ordering::SeqCst);
        for (to, from) in self.bytes.iter().zip(&bytes[..used]) { to.store(*from, Ordering::SeqCst); }
        self.sequence.store(next, Ordering::SeqCst);
        Ok(())
    }

    /// Try to copy it once: nothing when nothing is published, or while it is being written. The caller
    /// has its own limit of tries.
    pub fn snapshot(&self) -> Result<Option<D>, String> {
        let before = self.sequence.load(Ordering::SeqCst);
        if before == 0 || before & 1 != 0 { return Ok(None); }
        let mut bytes = Vec::new();
        for from in self.bytes {
            let value = from.load(Ordering::SeqCst);
            bytes.push(value);
            if value == 0 { break; }
        }
        if self.sequence.load(Ordering::SeqCst) != before { return Ok(None); }
        D::read_from(&bytes).map(Some)
    }
}
