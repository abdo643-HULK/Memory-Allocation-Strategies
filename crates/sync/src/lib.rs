extern crate alloc;
extern crate saga_pal as pal;

pub mod latch;
pub mod semaphore;

use saga_core::time::Duration;

use pal::sys;

pub use atomic::AtomicPrimitive;

pub use std::sync::{
	Barrier,
	LockResult,
	Mutex,
	MutexGuard,
	RwLock,
	RwLockReadGuard,
	RwLockWriteGuard,
	TryLockError,
	TryLockResult,
};

pub use spin::{Mutex as SpinMutex, MutexGuard as SpinMutexGuard, Once as SpinOnce};

pub mod spin {
	pub use spin::{
		mutex::{SpinMutex as Mutex, SpinMutexGuard as MutexGuard},
		once::Once,
	};
}

pub mod atomic {
	use saga_core::ptr::NonNull;

	#[cfg(not(loom))]
	pub use core::sync::atomic::*;
	#[cfg(loom)]
	pub use loom::sync::atomic::*;

	pub type Atomic<T> = <T as Primitive>::Atomic;

	/// A marker trait for primitive types which can be modified atomically.
	///
	/// This is an implementation detail for <code>[Atomic]\<T></code> which may disappear or be replaced at any time.
	///
	/// # Safety
	///
	/// Types implementing this trait must be primitives that can be modified atomically.
	///
	/// The associated `Self::Atomic` type must have the same size and bit validity as `Self`,
	/// but may have a higher alignment requirement, so the following `transmute`s are sound:
	///
	/// - `&mut Self::Atomic` as `&mut Self`
	/// - `Self` as `Self::Atomic` or the reverse
	pub unsafe trait Primitive: Sized + Copy + PartialEq {
		type Atomic: AtomicPrimitive;
	}

	pub trait AtomicPrimitive: Sized {
		type Primitive: Primitive;

		fn load(&self, order: crate::atomic::Ordering) -> Self::Primitive;
		fn store(&self, val: Self::Primitive, order: crate::atomic::Ordering);
		fn swap(&self, val: Self::Primitive, order: crate::atomic::Ordering) -> Self::Primitive;
		fn compare_exchange(
			&self,
			current: Self::Primitive,
			new: Self::Primitive,
			success: crate::atomic::Ordering,
			failure: crate::atomic::Ordering,
		) -> Result<Self::Primitive, Self::Primitive>;
		fn compare_exchange_weak(
			&self,
			current: Self::Primitive,
			new: Self::Primitive,
			success: crate::atomic::Ordering,
			failure: crate::atomic::Ordering,
		) -> Result<Self::Primitive, Self::Primitive>;
	}

	#[cfg(target_has_atomic = "8")]
	unsafe impl Primitive for bool {
		type Atomic = AtomicBool;
	}

	#[cfg(target_has_atomic = "8")]
	unsafe impl Primitive for u8 {
		type Atomic = AtomicU8;
	}

	#[cfg(target_has_atomic = "16")]
	unsafe impl Primitive for u16 {
		type Atomic = AtomicU16;
	}

	#[cfg(target_has_atomic = "32")]
	unsafe impl Primitive for u32 {
		type Atomic = AtomicU32;
	}

	#[cfg(target_has_atomic = "64")]
	unsafe impl Primitive for u64 {
		type Atomic = AtomicU64;
	}

	#[cfg(target_has_atomic = "ptr")]
	unsafe impl Primitive for usize {
		type Atomic = AtomicUsize;
	}

	#[cfg(target_has_atomic = "8")]
	unsafe impl Primitive for i8 {
		type Atomic = AtomicI8;
	}

	#[cfg(target_has_atomic = "16")]
	unsafe impl Primitive for i16 {
		type Atomic = AtomicI16;
	}

	#[cfg(target_has_atomic = "32")]
	unsafe impl Primitive for i32 {
		type Atomic = AtomicI32;
	}

	#[cfg(target_has_atomic = "64")]
	unsafe impl Primitive for i64 {
		type Atomic = AtomicI64;
	}

	#[cfg(target_has_atomic = "ptr")]
	unsafe impl Primitive for isize {
		type Atomic = AtomicIsize;
	}

	#[cfg(target_has_atomic = "ptr")]
	unsafe impl<T> Primitive for *const T {
		type Atomic = AtomicPtr<T>;
	}

	#[cfg(target_has_atomic = "ptr")]
	unsafe impl<T> Primitive for *mut T {
		type Atomic = AtomicPtr<T>;
	}

	#[cfg(target_has_atomic = "ptr")]
	unsafe impl<T> Primitive for NonNull<T> {
		type Atomic = AtomicPtr<T>;
	}

	#[cfg(target_has_atomic = "ptr")]
	unsafe impl<T> Primitive for Option<NonNull<T>> {
		type Atomic = AtomicPtr<T>;
	}

	// region: Atomic types

	macro_rules! delegate_atomic_ops {
		() => {
			fn load(&self, order: Ordering) -> Self::Primitive { self.load(order) }
			fn store(&self, val: Self::Primitive, order: Ordering) { self.store(val, order) }
			fn swap(&self, val: Self::Primitive, order: Ordering) -> Self::Primitive { self.swap(val, order) }
			fn compare_exchange(
				&self,
				current: Self::Primitive,
				new: Self::Primitive,
				success: Ordering,
				failure: Ordering,
			) -> Result<Self::Primitive, Self::Primitive> {
				self.compare_exchange(current, new, success, failure)
			}

			fn compare_exchange_weak(
				&self,
				current: Self::Primitive,
				new: Self::Primitive,
				success: Ordering,
				failure: Ordering,
			) -> Result<Self::Primitive, Self::Primitive> {
				self.compare_exchange_weak(current, new, success, failure)
			}
		};
	}

	impl AtomicPrimitive for AtomicBool {
		type Primitive = bool;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicU8 {
		type Primitive = u8;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicU16 {
		type Primitive = u16;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicU32 {
		type Primitive = u32;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicU64 {
		type Primitive = u64;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicI8 {
		type Primitive = i8;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicI16 {
		type Primitive = i16;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicI32 {
		type Primitive = i32;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicI64 {
		type Primitive = i64;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicIsize {
		type Primitive = isize;

		delegate_atomic_ops!();
	}

	impl AtomicPrimitive for AtomicUsize {
		type Primitive = usize;

		delegate_atomic_ops!();
	}

	impl<T> AtomicPrimitive for AtomicPtr<T> {
		type Primitive = *mut T;

		delegate_atomic_ops!();
	}

	// endregion: Atomic types
}

pub fn futex_wait<A: AtomicPrimitive>(futex: &A, expected: A::Primitive, timeout: Option<Duration>) -> bool {
	const INFINITE: u32 = 0xFFFFFFFF;

	pal::windows::sync::wait_on_address(
		futex,
		&expected,
		timeout
			.map(|timeout| timeout.as_millis().min(INFINITE as u128) as u32)
			.unwrap_or(sys::windows::INFINITE),
	)
}

pub fn futex_wake<A: AtomicPrimitive>(futex: &A) -> bool {
	pal::windows::sync::wake_by_address_single(futex);
	false
}

pub fn futex_wake_all<A: AtomicPrimitive>(futex: &A) { pal::windows::sync::wake_by_address_all(futex) }

pub trait FutexEx {
	fn wait(&self, expected: Self::Primitive)
	where
		Self: AtomicPrimitive,
	{
		futex_wait(self, expected, None);
	}

	fn wait_for(&self, expected: Self::Primitive, timeout: Duration) -> bool
	where
		Self: AtomicPrimitive,
	{
		futex_wait(self, expected, Some(timeout))
	}

	fn notify(&self)
	where
		Self: AtomicPrimitive,
	{
		futex_wake(self);
	}

	fn wake(&self)
	where
		Self: AtomicPrimitive,
	{
		futex_wake(self);
	}

	fn notify_all(&self)
	where
		Self: AtomicPrimitive,
	{
		futex_wake_all(self);
	}

	fn wake_all(&self)
	where
		Self: AtomicPrimitive,
	{
		futex_wake_all(self);
	}
}

impl<A: AtomicPrimitive> FutexEx for A {}

pub struct StickyCounter<A: AtomicPrimitive> {
	counter: A,
}

impl StickyCounter<atomic::AtomicU64> {
	pub const fn new() -> Self {
		Self {
			counter: atomic::AtomicU64::new(1),
		}
	}
}

const STICKY_COUNTER_IS_ZERO: usize = 1 << (usize::BITS - 1);
const STICKY_COUNTER_HELPED: usize = 1 << (usize::BITS - 2);

impl StickyCounter<atomic::AtomicUsize> {
	pub const fn new() -> Self {
		Self {
			counter: atomic::AtomicUsize::new(1),
		}
	}
}

impl Default for StickyCounter<atomic::AtomicUsize> {
	fn default() -> Self { Self::new() }
}

impl StickyCounter<atomic::AtomicUsize> {
	pub fn increment_if_not_zero(&self) -> bool {
		(self.counter.fetch_add(1, atomic::Ordering::AcqRel) & STICKY_COUNTER_IS_ZERO) == 0
	}

	pub fn decrement(&self) -> bool {
		match self.counter.fetch_sub(1, atomic::Ordering::Relaxed) {
			1 => {
				match self.counter.compare_exchange(
					0,
					STICKY_COUNTER_IS_ZERO,
					atomic::Ordering::AcqRel,
					atomic::Ordering::Relaxed,
				) {
					Ok(_val) => true,
					Err(val) => {
						match Self::is_helped(val)
							&& Self::is_helped(self.counter.swap(STICKY_COUNTER_IS_ZERO, atomic::Ordering::Release))
						{
							true => true,
							false => false,
						}
					},
				}
			},
			_ => false,
		}
	}

	pub fn load(&self) -> usize {
		let val = self.counter.load(atomic::Ordering::Acquire);
		let val = match val {
			0 => match self.counter.compare_exchange(
				0,
				STICKY_COUNTER_IS_ZERO | STICKY_COUNTER_HELPED,
				atomic::Ordering::AcqRel,
				atomic::Ordering::Relaxed,
			) {
				Ok(_) => return 0,
				Err(val) => val,
			},
			_ => val,
		};

		match Self::is_zero(val) {
			true => 0,
			false => val,
		}
	}

	fn is_zero(counter: usize) -> bool { counter & STICKY_COUNTER_IS_ZERO != 0 }

	fn is_helped(counter: usize) -> bool { counter & STICKY_COUNTER_HELPED != 0 }

	fn is_sticky(counter: usize) -> bool { Self::is_zero(counter) && Self::is_helped(counter) }
}
