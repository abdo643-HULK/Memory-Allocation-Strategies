#![allow(unused)]

use saga_core::{
	cell::Cell,
	marker::PhantomData,
	ops::{self, AddAssign, Deref, DerefMut, SubAssign},
	ptr::NonNull,
	slice,
};

use saga_sync::{
	AtomicPrimitive,
	atomic::{AtomicIsize, AtomicU32, AtomicUsize, Ordering},
};

type InvariantLifetime<'brand> = PhantomData<fn(&'brand ()) -> &'brand ()>;

#[macro_export]
macro_rules! try_alloc {
	// 	($allocator:ident, $ty:ty) => {
	// if cfg!(debug_assertions) {
	// let allocation = Allocator::alloc_debug(
	// $allocator,
	// core::alloc::Layout::new::<$ty>(),
	// file!(),
	// line!(),
	// );

	// allocation.map(|ptr| ptr.cast::<$ty>())
	// } else {
	// Allocator::alloc::<$ty>($allocator)
	// }
	// };
	($allocator:ident, $value:expr) => {{
		use $crate::allocator::AllocatorExt;

		if cfg!(debug_assertions) {
			AllocatorExt::alloc_debug_with($allocator, $value, file!(), line!())
		} else {
			AllocatorExt::alloc_with($allocator, $value)
		}
	}};
}

#[macro_export]
macro_rules! alloc_type {
	($allocator:ident, $ty:ty) => {{
		use $crate::allocator::AllocatorExt;

		match cfg!(debug_assertions) {
			true => {
				let allocation =
					AllocatorExt::alloc_debug($allocator, ::core::alloc::Layout::new::<$ty>(), file!(), line!());
				allocation.map(|ptr| ptr.cast::<$ty>())
			},
			false => AllocatorExt::allocate_one::<$ty>($allocator),
		}
	}};
}

macro_rules! try_null {
	($e:expr) => {
		match $e {
			None => return ::core::ptr::null_mut(),
			Some(e) => e,
		}
	};
}

macro_rules! try_err {
	($e:expr $(, $dbg_error_msg:literal)?) => {
		match $e {
			None => {
				#[cfg(debug_assertions)]
				{ $(saga_core::log::error!($dbg_error_msg))? }
				return Err($crate::AllocError);
			},
			Some(e) => e,
		}
	};
}

macro_rules! debug_assert {
	($($arg:tt)*) => {
		#[cfg(debug_assertions)]
		assert!($($arg)*);
	};
}

/// Entry point of thread panic.  For details on `panic`, see std::macros.
///
/// # Uses
///
/// Unlike [`panic!`], `debug_panic!` statements are only enabled in non
/// optimized builds by default. An optimized build will omit all
/// `debug_panic!` statements unless `-C debug-assertions` is passed to the
/// compiler.
///
/// # Examples
///
/// ```
/// // panic
/// debug_panic!();
///
/// // panic with a custom message
/// debug_panic!("panic");
/// ```
// #[macro_export]
macro_rules! debug_panic {
    ($($arg:tt)*) => (if cfg!(debug_assertions) { panic!($($arg)*); })
}

pub(crate) use debug_assert;
pub(crate) use debug_panic;
pub(crate) use try_err;
pub(crate) use try_null;

/// Aborts the process.
///
/// To abort, this function simply panics while panicking.
#[cfg(not(feature = "std"))]
pub fn abort() -> ! {
	struct Panic;

	impl Drop for Panic {
		fn drop(&mut self) {
			panic!("aborting the process");
		}
	}

	let _panic = Panic;
	panic!("aborting the process");
}

#[cfg(feature = "std")]
pub fn abort() -> ! { std::process::abort(); }

pub const fn initial_offset(grow_direction: GrowDirection, capacity: usize) -> usize {
	match grow_direction {
		GrowDirection::Forward => 0,
		GrowDirection::Backward => capacity,
	}
}

/// Update high tide mark atomically using compare-exchange loop.
///
/// This is a helper function for updating bytes_high_tide based on bytes_used.
/// Uses Relaxed ordering since statistics don't require synchronization.
///
/// # Example
///
/// ```ignore
/// update_high_tide_atomic(&self.bytes_used, &self.bytes_high_tide);
/// ```
#[inline]
pub fn update_high_tide_atomic<T: AtomicPrimitive>(bytes_used: &T, bytes_high_tide: &T)
where
	T::Primitive: Copy + PartialOrd,
{
	let current = bytes_used.load(Ordering::Relaxed);
	let mut high_tide = bytes_high_tide.load(Ordering::Relaxed);

	while current > high_tide {
		match bytes_high_tide.compare_exchange_weak(high_tide, current, Ordering::Relaxed, Ordering::Relaxed) {
			Ok(_) => break,
			Err(actual) => high_tide = actual,
		}
	}
}

/// Update high tide mark for local (non-atomic) mode.
///
/// This is a helper function for updating bytes_high_tide based on bytes_used.
///
/// # Example
///
/// ```ignore
/// update_high_tide_local(&self.bytes_used, &self.bytes_high_tide);
/// ```
#[inline]
pub fn update_high_tide_local<T: Copy + PartialOrd>(bytes_used: &Cell<T>, bytes_high_tide: &Cell<T>) {
	let bytes_used = bytes_used.get();
	if bytes_high_tide.get() < bytes_used {
		bytes_high_tide.set(bytes_used);
	}
}

// region: ThreadSafeCounter

#[derive(Debug, Default)]
pub struct ThreadSafeCounter {
	counter: AtomicIsize,
}

impl ThreadSafeCounter {
	#[inline(always)]
	pub const fn new(value: isize) -> Self {
		Self {
			counter: AtomicIsize::new(value),
		}
	}

	#[inline(always)]
	pub fn increment(&self) { self.add(1); }

	#[inline(always)]
	pub fn decrement(&self) { self.sub(1); }

	#[inline(always)]
	pub fn add(&self, value: isize) { self.counter.fetch_add(value, Ordering::Relaxed); }

	#[inline(always)]
	pub fn sub(&self, value: isize) { self.counter.fetch_sub(value, Ordering::Relaxed); }

	#[inline(always)]
	pub fn get(&self) -> isize { self.counter.load(Ordering::Acquire) }

	#[inline(always)]
	pub fn set(&self, value: isize) { self.counter.store(value, Ordering::Release); }

	#[inline(always)]
	pub fn reset(&self) { self.set(0); }
}

impl Clone for ThreadSafeCounter {
	#[inline(always)]
	fn clone(&self) -> Self {
		Self {
			counter: AtomicIsize::new(self.get()),
		}
	}
}

impl PartialEq for ThreadSafeCounter {
	#[inline(always)]
	fn eq(&self, other: &Self) -> bool { self.get() == other.get() }
}

impl Eq for ThreadSafeCounter {}

impl AddAssign<isize> for ThreadSafeCounter {
	#[inline(always)]
	fn add_assign(&mut self, rhs: isize) { self.add(rhs); }
}

impl SubAssign<isize> for ThreadSafeCounter {
	#[inline(always)]
	fn sub_assign(&mut self, rhs: isize) { self.sub(rhs); }
}

// endregion: ThreadSafeCounter

// region: AddOnlyCounter

#[derive(Debug, Default)]
pub struct AddOnlyCounter {
	counter: AtomicUsize,
}

impl AddOnlyCounter {
	#[inline(always)]
	pub const fn new(value: usize) -> Self {
		Self {
			counter: AtomicUsize::new(value),
		}
	}

	#[inline(always)]
	pub fn increment(&self) { self.counter.fetch_add(1, Ordering::Relaxed); }

	#[inline(always)]
	pub fn add(&self, value: usize) { self.counter.fetch_add(value, Ordering::Relaxed); }

	#[inline(always)]
	pub fn get(&self) -> usize { self.counter.load(Ordering::Relaxed) }
}

impl Clone for AddOnlyCounter {
	#[inline(always)]
	fn clone(&self) -> Self {
		Self {
			counter: AtomicUsize::new(self.get()),
		}
	}
}

// endregion: AddOnlyCounter

mod constparse {
	// Based on Gist by DutchGhost
	// https://gist.github.com/DutchGhost/d8604a3c796479777fe9f5e25d855cfd
	// Changes:
	// - Conditional compilation to support either 64 or 32-bit
	// - Added panic error message
	// - Added convenience function parse_unwrap
	// - Added tests

	#![allow(clippy::as_conversions)]

	#[cfg(target_pointer_width = "64")]
	const POW_LENGTH: usize = 20;

	#[cfg(target_pointer_width = "32")]
	const POW_LENGTH: usize = 10;

	#[cfg(target_pointer_width = "64")]
	pub(crate) const POW10: [usize; POW_LENGTH] = [
		10_000_000_000_000_000_000,
		1_000_000_000_000_000_000,
		100_000_000_000_000_000,
		10_000_000_000_000_000,
		1_000_000_000_000_000,
		100_000_000_000_000,
		10_000_000_000_000,
		1_000_000_000_000,
		100_000_000_000,
		10_000_000_000,
		1_000_000_000,
		100_000_000,
		10_000_000,
		1_000_000,
		100_000,
		10_000,
		1_000,
		100,
		10,
		1,
	];

	#[cfg(target_pointer_width = "32")]
	pub(crate) const POW10: [usize; POW_LENGTH] = [
		1_000_000_000,
		100_000_000,
		10_000_000,
		1_000_000,
		100_000,
		10_000,
		1_000,
		100,
		10,
		1,
	];

	macro_rules! try_const {
		($e:expr) => {
			match $e {
				Ok(ok) => ok,
				Err(e) => return Err(e),
			}
		};
	}

	macro_rules! const_index {
		($e:expr, else $($or:tt)*) => {
			match $e {
				ConstIndex::Break => $($or)*,
				ConstIndex::Continue(index) => index
			}
		}
	}

	#[derive(Clone, Copy, Debug)]
	pub enum ParseIntError {
		InvalidDigit,
		Overflow,
	}

	#[derive(Debug, Clone, Copy)]
	enum ConstIndex {
		Continue(usize),
		Break,
	}

	impl ConstIndex {
		const fn next(&self) -> Self {
			match *self {
				Self::Continue(n) if n > 0 => ConstIndex::Continue(n - 1),
				_ => ConstIndex::Break,
			}
		}
	}

	const fn parse_byte(b: u8) -> Result<usize, ParseIntError> {
		let r = b.wrapping_sub(48);

		if r > 9 { Err(ParseIntError::InvalidDigit) } else { Ok(r as usize) }
	}

	const fn parse_inner(
		bytes: &[u8],
		current_index: ConstIndex,
		index_into_const_table: ConstIndex,
	) -> Result<usize, ParseIntError> {
		if bytes.len() > POW_LENGTH {
			return Err(ParseIntError::Overflow);
		}

		let index = const_index!(current_index, else return Ok(0));
		let index_const_table = const_index!(index_into_const_table, else return Ok(0));

		let r = try_const!(parse_byte(bytes[index])) * POW10[index_const_table];

		let tail = try_const!(parse_inner(bytes, current_index.next(), index_into_const_table.next()));

		Ok(tail + r)
	}

	pub const fn parse(b: &str) -> Result<usize, ParseIntError> {
		parse_inner(
			b.as_bytes(),
			ConstIndex::Continue(b.len() - 1),
			ConstIndex::Continue(POW_LENGTH - 1),
		)
	}

	pub const fn parse_unwrap(b: &str) -> usize {
		match parse(b) {
			Ok(t) => t,
			_ => panic!("Could not parse string into a usize"),
		}
	}

	pub const fn parse_usize_simple(s: &str) -> usize {
		let mut bytes = s.as_bytes();
		let mut val = 0;
		while let [byte, rest @ ..] = bytes {
			assert!(b'0' <= *byte && *byte <= b'9', "invalid digit");
			val = val * 10 + (*byte - b'0') as usize;
			bytes = rest;
		}
		val
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn test_correctly_parses() {
			assert_eq!(parse_unwrap("400"), 400);
			assert_eq!(parse_unwrap("1024"), 1024);
			assert_eq!(parse_unwrap("999999"), 999_999);
		}

		#[test]
		#[should_panic(expected = "Could not parse string into a usize")]
		fn test_panics_with_bad_data() { parse_unwrap("ABC"); }

		#[test]
		#[should_panic(expected = "Could not parse string into a usize")]
		fn test_panics_with_overflow() { parse_unwrap("40000000000000000000000000"); }
	}
}

pub use constparse::parse_unwrap;
pub use saga_core::scope_guard::ScopeGuard;

use crate::allocator::GrowDirection;

mod sys {
	use saga_core::ops::{Deref, DerefMut};

	#[allow(non_camel_case_types)]
	#[repr(transparent)]
	#[derive(Debug, Clone, Copy)]
	pub struct pthread_t(usize);

	impl Deref for pthread_t {
		type Target = usize;

		fn deref(&self) -> &Self::Target { &self.0 }
	}

	impl DerefMut for pthread_t {
		fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
	}

	#[cfg(target_env = "apple")]
	pub mod pthread_ext {
		use saga_core::ffi::c_int;

		use super::pthread_t;

		extern "C" {
			pub fn pthread_thread_id_np(thread: pthread_t, thread_id: *mut u64) -> c_int;
		}
	}
}

pub struct PThreadId {
	id: sys::pthread_t,
}

impl PThreadId {}

impl PartialEq for PThreadId {
	fn eq(&self, other: &Self) -> bool {
		#[cfg(unix)]
		{
			extern "C" {
				fn pthread_equal(thread1: sys::pthread_t, thread2: sys::pthread_t) -> core::ffi::c_int;
			}

			!(matches!(unsafe { pthread_equal(self.id, other.id) }, 0))
		}

		#[cfg(not(unix))]
		false
	}
}

impl Eq for PThreadId {}

#[derive(Debug)]
pub struct OwnedSlice<T> {
	pub ptr: NonNull<T>,
	pub len: usize,
	_marker: PhantomData<[T]>,
}

impl<T> OwnedSlice<T> {
	#[inline]
	pub const fn len(&self) -> usize { self.len }

	#[inline]
	pub const fn is_empty(&self) -> bool { self.len == 0 }

	#[inline]
	pub const fn as_ptr(&self) -> *const T { self.ptr.as_ptr() }

	#[inline]
	pub fn as_mut_ptr(&mut self) -> *mut T { self.ptr.as_ptr() }

	#[inline]
	pub const fn from_raw_parts(ptr: NonNull<T>, len: usize) -> Self {
		Self {
			ptr,
			len,
			_marker: PhantomData,
		}
	}
}

impl<T> Deref for OwnedSlice<T> {
	type Target = [T];

	fn deref(&self) -> &Self::Target { unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.len) } }
}

impl<T> DerefMut for OwnedSlice<T> {
	fn deref_mut(&mut self) -> &mut Self::Target { unsafe { slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) } }
}

impl<T> AsRef<[T]> for OwnedSlice<T> {
	fn as_ref(&self) -> &[T] { unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.len) } }
}

impl<T> AsMut<[T]> for OwnedSlice<T> {
	fn as_mut(&mut self) -> &mut [T] { unsafe { slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) } }
}

impl<T> From<NonNull<[T]>> for OwnedSlice<T> {
	#[inline]
	fn from(ptr: NonNull<[T]>) -> Self {
		Self {
			ptr: ptr.cast(),
			len: ptr.len(),
			_marker: PhantomData,
		}
	}
}
