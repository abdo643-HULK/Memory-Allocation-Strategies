#![cfg_attr(not(any(feature = "build", test)), no_std)]
#![cfg_attr(feature = "nightly", feature(try_trait_v2))]

// #[cfg(feature = "alloc")]
extern crate alloc as std_alloc;

mod breakpoint;
mod macros;

pub mod alloc;
pub mod clone;
pub mod hint;
pub mod io;
pub mod iter;
pub mod maybe_uninit;
pub mod mem;
pub mod num;
pub mod ops;
pub mod ptr;
pub mod size;
pub mod target;

use macros::*;

pub use ::{
	bitflags,
	bitflags::{bitflags, bitflags_match},
	cfg_if::cfg_if,
	core::{
		any,
		arch,
		array,
		ascii,
		assert,
		assert_eq,
		assert_ne,
		borrow,
		cell,
		cfg,
		char,
		column,
		compile_error,
		concat,
		convert,
		debug_assert,
		debug_assert_eq,
		debug_assert_ne,
		default,
		env,
		error,
		f32,
		f64,
		ffi,
		file,
		fmt,
		format_args,
		future,
		hash,
		include,
		include_bytes,
		include_str,
		line,
		marker,
		matches,
		module_path,
		net,
		option,
		option_env,
		panic,
		primitive,
		result,
		str,
		stringify,
		task,
		time,
		todo,
		unimplemented,
		unreachable,
		write,
		writeln,
	},
	static_assertions,
	type_uuid::{TypeUuid, TypeUuidDynamic},
};

// #[macro_export]
// macro_rules! panic {
// 	($($tt:tt)*) => { ::core::panic!($($tt)*) };
// }

pub use crate::cache_padded::CachePadded;

pub trait Conditional<const CONDITION: bool> {
	type Type;
}

impl<T, F> Conditional<true> for (T, F) {
	type Type = T;
}

impl<T, F> Conditional<false> for (T, F) {
	type Type = F;
}

pub type If<const CONDITION: bool, T, F> = <(T, F) as Conditional<CONDITION>>::Type;

pub struct Assert<const CHECK: bool>;

pub trait IsTrue {}
impl IsTrue for Assert<true> {}

pub trait IsFalse {}
impl IsFalse for Assert<false> {}

pub struct Mobile {
	ambient_occlusion: bool,
	deffered_shading: bool,
	distance_field: bool,
	movable_spotlight_shadows: bool,
	use_extened_g_buffer: bool,
	scene_depth_aux_required: bool,
}

pub struct Options<T>(T);

pub type MobileOptions = Options<Mobile>;

pub mod slice {
	use core::ops;

	pub use ::core::slice::{
		ChunkBy,
		ChunkByMut,
		Chunks,
		ChunksExact,
		ChunksExactMut,
		ChunksMut,
		EscapeAscii,
		GetDisjointMutError,
		Iter,
		IterMut,
		RChunks,
		RChunksExact,
		RChunksExactMut,
		RChunksMut,
		RSplit,
		RSplitMut,
		RSplitN,
		RSplitNMut,
		SliceIndex,
		Split,
		SplitInclusive,
		SplitInclusiveMut,
		SplitMut,
		SplitN,
		SplitNMut,
		Windows,
		from_mut,
		from_raw_parts,
		from_raw_parts_mut,
		from_ref,
	};
	pub use ::memchr;

	pub const fn empty<'a, T>() -> &'a [T] { &[] }

	#[track_caller]
	#[must_use]
	pub fn range<R>(range: R, bounds: ops::RangeTo<usize>) -> ops::Range<usize>
	where
		R: ops::RangeBounds<usize>,
	{
		let len = bounds.end;

		let start = match range.start_bound() {
			ops::Bound::Included(&start) => start,
			ops::Bound::Excluded(start) => start.checked_add(1).unwrap_or_else(|| slice_start_index_overflow_fail()),
			ops::Bound::Unbounded => 0,
		};

		let end = match range.end_bound() {
			ops::Bound::Included(end) => end.checked_add(1).unwrap_or_else(|| slice_end_index_overflow_fail()),
			ops::Bound::Excluded(&end) => end,
			ops::Bound::Unbounded => len,
		};

		if start > end {
			slice_index_order_fail(start, end);
		}
		if end > len {
			slice_end_index_len_fail(end, len);
		}

		ops::Range { start, end }
	}

	#[cfg_attr(not(feature = "panic_immediate_abort"), inline(never), cold)]
	#[cfg_attr(feature = "panic_immediate_abort", inline)]
	#[track_caller]
	fn slice_start_index_len_fail(index: usize, len: usize) -> ! {
		panic!(
			// "slice start index is out of range for slice",
			"range start index {index} out of range for slice of length {len}",
			// index: usize,
			// len: usize,
		)
	}

	#[cfg_attr(not(feature = "panic_immediate_abort"), inline(never), cold)]
	#[cfg_attr(feature = "panic_immediate_abort", inline)]
	#[track_caller]
	fn slice_end_index_len_fail(index: usize, len: usize) -> ! {
		panic!(
			// "slice end index is out of range for slice",
			"range end index {index} out of range for slice of length {len}",
			// index: usize,
			// len: usize,
		)
	}

	#[cfg_attr(not(feature = "panic_immediate_abort"), inline(never), cold)]
	#[cfg_attr(feature = "panic_immediate_abort", inline)]
	#[track_caller]
	fn slice_index_order_fail(index: usize, end: usize) -> ! {
		panic!(
			// "slice index start is larger than end",
			"slice index starts at {index} but ends at {end}",
			// index: usize,
			// end: usize,
		)
	}

	#[cfg_attr(not(feature = "panic_immediate_abort"), inline(never), cold)]
	#[cfg_attr(feature = "panic_immediate_abort", inline)]
	#[track_caller]
	const fn slice_start_index_overflow_fail() -> ! {
		panic!("attempted to index slice from after maximum usize");
	}

	#[cfg_attr(not(feature = "panic_immediate_abort"), inline(never), cold)]
	#[cfg_attr(feature = "panic_immediate_abort", inline)]
	#[track_caller]
	const fn slice_end_index_overflow_fail() -> ! {
		panic!("attempted to index slice up to maximum usize");
	}
}

pub mod cmp {
	pub use core::cmp::*;

	pub mod u32 {
		pub const fn min(a: u32, b: u32) -> u32 { [a, b][(a > b) as usize] }
		pub const fn max(a: u32, b: u32) -> u32 { [a, b][(a < b) as usize] }
	}

	pub mod u64 {
		pub const fn min(a: u64, b: u64) -> u64 { [a, b][(a > b) as usize] }
		pub const fn max(a: u64, b: u64) -> u64 { [a, b][(a < b) as usize] }
	}

	pub mod i32 {
		pub const fn min(a: i32, b: i32) -> i32 { [a, b][(a > b) as usize] }
		pub const fn max(a: i32, b: i32) -> i32 { [a, b][(a < b) as usize] }
	}

	pub mod i64 {
		pub const fn min(a: i64, b: i64) -> i64 { [a, b][(a > b) as usize] }
		pub const fn max(a: i64, b: i64) -> i64 { [a, b][(a < b) as usize] }
	}

	pub mod usize {
		pub const fn min(a: usize, b: usize) -> usize { [a, b][(a > b) as usize] }
		pub const fn max(a: usize, b: usize) -> usize { [a, b][(a < b) as usize] }
	}
}

pub mod pin {
	pub use core::pin::{Pin, pin};

	#[cfg(feature = "unsafe_pinned")]
	pub use core::pin::UnsafePinned;

	#[cfg(not(feature = "unsafe_pinned"))]
	pub use self::unsafe_pinned::UnsafePinned;

	mod unsafe_pinned {
		#[cfg(feature = "dispatch_from_dyn")]
		use core::marker::DispatchFromDyn;
		#[cfg(feature = "coerce_unsized")]
		use core::ops::CoerceUnsized;
		use core::{cell::UnsafeCell, fmt, pin::Pin, ptr};

		/// This type provides a way to entirely opt-out of typical aliasing rules;
		/// specifically, `&mut UnsafePinned<T>` is not guaranteed to be a unique pointer.
		/// This also subsumes the effects of `UnsafeCell`, i.e., `&UnsafePinned<T>` may point to data
		/// that is being mutated.
		///
		/// However, even if you define your type like `pub struct Wrapper(UnsafePinned<...>)`, it is still
		/// very risky to have an `&mut Wrapper` that aliases anything else. Many functions that work
		/// generically on `&mut T` assume that the memory that stores `T` is uniquely owned (such as
		/// `mem::swap`). In other words, while having aliasing with `&mut Wrapper` is not immediate
		/// Undefined Behavior, it is still unsound to expose such a mutable reference to code you do not
		/// control! Techniques such as pinning via [`Pin`] are needed to ensure soundness.
		///
		/// Similar to [`UnsafeCell`](crate::cell::UnsafeCell), `UnsafePinned` will not usually show up in
		/// the public API of a library. It is an internal implementation detail of libraries that need to
		/// support aliasing mutable references.
		///
		/// This type blocks niches the same way `UnsafeCell` does.
		#[repr(transparent)]
		pub struct UnsafePinned<T: ?Sized> {
			_pin: core::marker::PhantomPinned,
			value: UnsafeCell<T>,
		}

		static_assertions::assert_impl_all!(UnsafePinned<u8>: Send, Sync);
		static_assertions::assert_not_impl_any!(UnsafePinned<u8>: Unpin);

		// Override the manual `!Sync` in `UnsafeCell`.
		unsafe impl<T: ?Sized + Sync> Sync for UnsafePinned<T> {}

		/// When this type is used, that almost certainly means safe APIs need to use pinning to avoid the
		/// aliases from becoming invalidated. Therefore let's mark this as `!Unpin`. You can always opt
		/// back in to `Unpin` with an `impl` block, provided your API is still sound while unpinned.
		#[cfg(feature = "negative_impls")]
		impl<T: ?Sized> !Unpin for UnsafePinned<T> {}

		// `Send` and `Sync` are inherited from `T`. This is similar to `SyncUnsafeCell`, since
		// we eventually concluded that `UnsafeCell` implicitly making things `!Sync` is sometimes
		// unergonomic. A type that needs to be `!Send`/`!Sync` should really have an explicit
		// opt-out itself, e.g. via an `PhantomData<*mut T>` or (one day) via `impl !Send`/`impl !Sync`.

		impl<T> UnsafePinned<T> {
			/// Constructs a new instance of `UnsafePinned` which will wrap the specified value.
			///
			/// All access to the inner value through `&UnsafePinned<T>` or `&mut UnsafePinned<T>` or
			/// `Pin<&mut UnsafePinned<T>>` requires `unsafe` code.
			#[inline(always)]
			#[must_use]
			pub const fn new(value: T) -> Self {
				UnsafePinned {
					value: UnsafeCell::new(value),
					_pin: core::marker::PhantomPinned,
				}
			}

			/// Unwraps the value, consuming this `UnsafePinned`.
			#[inline(always)]
			#[must_use]
			#[cfg(feature = "const_precise_live_drops")]
			pub const fn into_inner(self) -> T { self.value.into_inner() }

			#[inline(always)]
			#[must_use]
			#[cfg(not(feature = "const_precise_live_drops"))]
			pub fn into_inner(self) -> T { self.value.into_inner() }
		}

		impl<T: ?Sized> UnsafePinned<T> {
			/// Get read-write access to the contents of a pinned `UnsafePinned`.
			#[inline(always)]
			#[must_use]
			pub const fn get_mut_pinned(self: Pin<&mut Self>) -> *mut T {
				// SAFETY: we're not using `get_unchecked_mut` to unpin anything
				unsafe { self.get_unchecked_mut() }.get_mut_unchecked()
			}

			/// Get read-write access to the contents of an `UnsafePinned`.
			///
			/// You should usually be using `get_mut_pinned` instead to explicitly track the fact that this
			/// memory is "pinned" due to there being aliases.
			#[inline(always)]
			#[must_use]
			pub const fn get_mut_unchecked(&mut self) -> *mut T { ptr::from_mut(self) as *mut T }

			/// Get mutable access to the contents of a shared `UnsafePinned`.
			///
			/// This can be cast to a pointer of any kind. When creating references, you must uphold the
			/// aliasing rules; see [`UnsafeCell`] for more discussion and caveats.
			///
			/// [`UnsafeCell`]: crate::cell::UnsafeCell#aliasing-rules
			///
			/// ```rust,no_run
			/// #![feature(unsafe_pinned)]
			/// use std::pin::UnsafePinned;
			///
			/// unsafe {
			///     let mut x = UnsafePinned::new(0);
			///     let ptr = x.get();
			///     x.get_mut_unchecked().write(1);
			///     assert_eq!(ptr.read(), 1);
			/// }
			/// ```
			#[inline(always)]
			#[must_use]
			pub const fn get(&self) -> *mut T { self.value.get() }

			/// Gets an immutable pointer to the wrapped value.
			///
			/// The difference from [`get`] is that this function accepts a raw pointer, which is useful to
			/// avoid the creation of temporary references.
			///
			/// [`get`]: UnsafePinned::get
			#[inline(always)]
			#[must_use]
			pub const fn raw_get(this: *const Self) -> *mut T { this as *const T as *mut T }

			/// Gets a mutable pointer to the wrapped value.
			///
			/// The difference from [`get_mut_pinned`] and [`get_mut_unchecked`] is that this function
			/// accepts a raw pointer, which is useful to avoid the creation of temporary references.
			///
			/// [`get_mut_pinned`]: UnsafePinned::get_mut_pinned
			/// [`get_mut_unchecked`]: UnsafePinned::get_mut_unchecked
			#[inline(always)]
			#[must_use]
			pub const fn raw_get_mut(this: *mut Self) -> *mut T { this as *mut T }
		}

		impl<T: Default> Default for UnsafePinned<T> {
			/// Creates an `UnsafePinned`, with the `Default` value for T.
			fn default() -> Self { UnsafePinned::new(T::default()) }
		}

		// #[cfg(feature = "const_trait_impl")]
		// impl<T> const From<T> for UnsafePinned<T> {
		// 	/// Creates a new `UnsafePinned<T>` containing the given value.
		// 	fn from(value: T) -> Self { UnsafePinned::new(value) }
		// }

		#[cfg(not(feature = "const_trait_impl"))]
		impl<T> From<T> for UnsafePinned<T> {
			/// Creates a new `UnsafePinned<T>` containing the given value.
			fn from(value: T) -> Self { UnsafePinned::new(value) }
		}

		impl<T: ?Sized> fmt::Debug for UnsafePinned<T> {
			fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
				f.debug_struct("UnsafePinned").finish_non_exhaustive()
			}
		}

		#[cfg(feature = "coerce_unsized")]
		impl<T: CoerceUnsized<U>, U> CoerceUnsized<UnsafePinned<U>> for UnsafePinned<T> {}

		// Allow types that wrap `UnsafePinned` to also implement `DispatchFromDyn`
		// and become dyn-compatible method receivers.
		// Note that currently `UnsafePinned` itself cannot be a method receiver
		// because it does not implement Deref.
		// In other words:
		// `self: UnsafePinned<&Self>` won't work
		// `self: UnsafePinned<Self>` becomes possible
		// FIXME(unsafe_pinned) this logic is copied from UnsafeCell, is it still sound?
		#[cfg(feature = "dispatch_from_dyn")]
		// #[unstable(feature = "unsafe_pinned", issue = "125735")]
		impl<T: DispatchFromDyn<U>, U> DispatchFromDyn<UnsafePinned<U>> for UnsafePinned<T> {}

		// FIXME(unsafe_pinned): impl PinCoerceUnsized for UnsafePinned<T>?
	}
}

pub mod log {
	pub use crate::{debug_error, debug_log_debug, debug_warn};
	pub use ::log::*;

	#[macro_export]
	macro_rules! debug_log_debug {
		($($arg:tt)*) => (if cfg!(debug_assertions) { $crate::log::debug!($($arg)*); })
	}

	#[macro_export]
	macro_rules! debug_error {
		($($arg:tt)*) => (if cfg!(debug_assertions) { $crate::log::error!($($arg)*); })
	}

	#[macro_export]
	macro_rules! debug_warn {
		($($arg:tt)*) => (if cfg!(debug_assertions) { $crate::log::warn!($($arg)*); })
	}
}

mod cache_padded {
	use core::{
		fmt,
		ops::{Deref, DerefMut},
	};

	/// Pads and aligns a value to the length of a cache line.
	///
	/// In concurrent programming, sometimes it is desirable to make sure commonly accessed pieces of
	/// data are not placed into the same cache line. Updating an atomic value invalidates the whole
	/// cache line it belongs to, which makes the next access to the same cache line slower for other
	/// CPU cores. Use `cache_padded!` to ensure updating one piece of data doesn't invalidate other
	/// cached data.
	///
	/// # Size and alignment
	///
	/// Cache lines are assumed to be N bytes long, depending on the architecture:
	///
	/// * On x86-64, aarch64, and powerpc64, N = 128.
	/// * On arm, mips, mips64, sparc, and hexagon, N = 32.
	/// * On all others, N = 64.
	///
	/// Note that N is just a reasonable guess and is not guaranteed to match the actual cache line
	/// length of the machine the program is running on. On modern Intel architectures, spatial
	/// prefetcher is pulling pairs of 64-byte cache lines at a time, so we pessimistically assume that
	/// cache lines are 128 bytes long.
	///
	/// # Examples
	///
	/// Alignment and padding:
	///
	/// ```
	/// core::cache_padded! {
	///     #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	///     pub struct CachePadded<T>(T);
	/// }
	///
	/// impl<T> CachePadded<T> {
	///     pub fn new(T) -> Self {
	///         Self(T)
	///     }
	/// }
	///
	/// let array = [CachePadded::new(1i8), CachePadded::new(2i8)];
	/// let addr1 = &*array[0] as *const i8 as usize;
	/// let addr2 = &*array[1] as *const i8 as usize;
	///
	/// assert!(addr2 - addr1 >= 32);
	/// assert_eq!(addr1 % 32, 0);
	/// assert_eq!(addr2 % 32, 0);
	/// ```
	///
	/// When building a concurrent queue with a head and a tail index, it is wise to place them in
	/// different cache lines so that concurrent threads pushing and popping elements don't invalidate
	/// each other's cache lines:
	///
	/// ```
	/// use core::sync::atomic::AtomicUsize;
	///
	/// core::cache_padded! {
	///     #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	///     pub struct CachePadded<T>(T);
	/// }
	///
	/// struct Queue<T> {
	///     head: CachePadded<AtomicUsize>,
	///     tail: CachePadded<AtomicUsize>,
	///     buffer: *mut T,
	/// }
	/// ```
	#[macro_export]
	macro_rules! cache_padded {
		(
			$($tt:tt)*
			// $(#[$outer:meta])*
			// $($vis:vis)? $name:ident
		) => {
			// Starting from Intel's Sandy Bridge, spatial prefetcher is now pulling pairs of 64-byte cache
			// lines at a time, so we have to align to 128 bytes rather than 64.
			//
			// Sources:
			// - https://www.intel.com/content/dam/www/public/us/en/documents/manuals/64-ia-32-architectures-optimization-manual.pdf
			// - https://github.com/facebook/folly/blob/1b5288e6eea6df074758f877c849b6e73bbb9fbb/folly/lang/Align.h#L107
			//
			// ARM's big.LITTLE architecture has asymmetric cores and "big" cores have 128-byte cache line size.
			//
			// Sources:
			// - https://www.mono-project.com/news/2016/09/12/arm64-icache/
			//
			// powerpc64 has 128-byte cache line size.
			//
			// Sources:
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_ppc64x.go#L9
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/powerpc/include/asm/cache.h#L26
			#[cfg_attr(
				any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "powerpc64",),
				repr(align(128))
			)]
			// arm, mips, mips64, sparc, and hexagon have 32-byte cache line size.
			//
			// Sources:
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_arm.go#L7
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips.go#L7
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mipsle.go#L7
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_mips64x.go#L9
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/sparc/include/asm/cache.h#L17
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/hexagon/include/asm/cache.h#L12
			#[cfg_attr(
				any(
					target_arch = "arm",
					target_arch = "mips",
					target_arch = "mips32r6",
					target_arch = "mips64",
					target_arch = "mips64r6",
					target_arch = "sparc",
					target_arch = "hexagon",
				),
				repr(align(32))
			)]
			// x86, wasm, riscv, and sparc64 have 64-byte cache line size.
			//
			// Sources:
			// - https://github.com/golang/go/blob/dda2991c2ea0c5914714469c4defc2562a907230/src/internal/cpu/cpu_x86.go#L9
			// - https://github.com/golang/go/blob/3dd58676054223962cd915bb0934d1f9f489d4d2/src/internal/cpu/cpu_wasm.go#L7
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/riscv/include/asm/cache.h#L10
			// - https://github.com/torvalds/linux/blob/3516bd729358a2a9b090c1905bd2a3fa926e24c6/arch/sparc/include/asm/cache.h#L19
			//
			// All others are assumed to have 64-byte cache line size.
			#[cfg_attr(
				not(any(
					target_arch = "x86_64",
					target_arch = "aarch64",
					target_arch = "powerpc64",
					target_arch = "arm",
					target_arch = "mips",
					target_arch = "mips32r6",
					target_arch = "mips64",
					target_arch = "mips64r6",
					target_arch = "sparc",
					target_arch = "hexagon",
				)),
				repr(align(64))
			)]
			$($tt)*
			// $(#[$outer])*
			// $($vis)? struct $name {}
		};
	}

	cache_padded! {
		/// Pads and aligns a value to the length of a cache line.
		///
		/// In concurrent programming, sometimes it is desirable to make sure commonly accessed pieces of
		/// data are not placed into the same cache line. Updating an atomic value invalidates the whole
		/// cache line it belongs to, which makes the next access to the same cache line slower for other
		/// CPU cores. Use `CachePadded` to ensure updating one piece of data doesn't invalidate other
		/// cached data.
		///
		/// # Size and alignment
		///
		/// Cache lines are assumed to be N bytes long, depending on the architecture:
		///
		/// * On x86-64, aarch64, and powerpc64, N = 128.
		/// * On arm, mips, mips64, sparc, and hexagon, N = 32.
		/// * On all others, N = 64.
		///
		/// Note that N is just a reasonable guess and is not guaranteed to match the actual cache line
		/// length of the machine the program is running on. On modern Intel architectures, spatial
		/// prefetcher is pulling pairs of 64-byte cache lines at a time, so we pessimistically assume that
		/// cache lines are 128 bytes long.
		///
		/// The size of `CachePadded<T>` is the smallest multiple of N bytes large enough to accommodate
		/// a value of type `T`.
		///
		/// The alignment of `CachePadded<T>` is the maximum of N bytes and the alignment of `T`.
		///
		/// # Examples
		///
		/// Alignment and padding:
		///
		/// ```
		/// use core::CachePadded;
		///
		/// let array = [CachePadded::new(1i8), CachePadded::new(2i8)];
		/// let addr1 = &*array[0] as *const i8 as usize;
		/// let addr2 = &*array[1] as *const i8 as usize;
		///
		/// assert!(addr2 - addr1 >= 32);
		/// assert_eq!(addr1 % 32, 0);
		/// assert_eq!(addr2 % 32, 0);
		/// ```
		///
		/// When building a concurrent queue with a head and a tail index, it is wise to place them in
		/// different cache lines so that concurrent threads pushing and popping elements don't invalidate
		/// each other's cache lines:
		///
		/// ```
		/// use core::CachePadded;
		/// use core::sync::atomic::AtomicUsize;
		///
		/// struct Queue<T> {
		///     head: CachePadded<AtomicUsize>,
		///     tail: CachePadded<AtomicUsize>,
		///     buffer: *mut T,
		/// }
		/// ```
		#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
		pub struct CachePadded<T> {
			value: T,
		}
	}

	unsafe impl<T: Send> Send for CachePadded<T> {}
	unsafe impl<T: Sync> Sync for CachePadded<T> {}

	impl<T> CachePadded<T> {
		/// Pads and aligns a value to the length of a cache line.
		///
		/// # Examples
		///
		/// ```
		/// let padded_value = CachePadded::new(1);
		/// ```
		pub const fn new(t: T) -> CachePadded<T> { CachePadded::<T> { value: t } }

		/// Returns the inner value.
		///
		/// # Examples
		///
		/// ```
		/// let padded_value = CachePadded::new(7);
		/// let value = padded_value.into_inner();
		/// assert_eq!(value, 7);
		/// ```
		pub fn into_inner(self) -> T { self.value }
	}

	impl<T> Deref for CachePadded<T> {
		type Target = T;

		fn deref(&self) -> &T { &self.value }
	}

	impl<T> DerefMut for CachePadded<T> {
		fn deref_mut(&mut self) -> &mut T { &mut self.value }
	}

	impl<T: fmt::Debug> fmt::Debug for CachePadded<T> {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			f.debug_struct("CachePadded").field("value", &self.value).finish()
		}
	}

	impl<T> From<T> for CachePadded<T> {
		fn from(t: T) -> Self { CachePadded::new(t) }
	}

	impl<T: fmt::Display> fmt::Display for CachePadded<T> {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.value, f) }
	}
}

pub mod scope_guard {
	use core::{
		mem::ManuallyDrop,
		ops::{Deref, DerefMut},
	};

	pub fn guard<T, F: FnOnce(T)>(value: T, func: F) -> ScopeGuard<T, F> { ScopeGuard::new(value, func) }

	#[derive(Debug)]
	pub struct ScopeGuard<T, F: FnOnce(T)> {
		inner: ManuallyDrop<T>,
		func: ManuallyDrop<F>,
	}

	impl<T, F: FnOnce(T)> ScopeGuard<T, F> {
		#[inline]
		pub const fn new(value: T, func: F) -> Self {
			Self {
				inner: ManuallyDrop::new(value),
				func: ManuallyDrop::new(func),
			}
		}
	}

	impl<T, F: FnOnce(T)> Deref for ScopeGuard<T, F> {
		type Target = T;

		#[inline]
		fn deref(&self) -> &Self::Target { &*self.inner }
	}

	impl<T, F: FnOnce(T)> DerefMut for ScopeGuard<T, F> {
		#[inline]
		fn deref_mut(&mut self) -> &mut Self::Target { &mut self.inner }
	}

	impl<T, F: FnOnce(T)> Drop for ScopeGuard<T, F> {
		#[inline]
		fn drop(&mut self) {
			unsafe {
				let func = ManuallyDrop::take(&mut self.func);
				func(ManuallyDrop::take(&mut self.inner))
			}
		}
	}

	#[macro_export]
	macro_rules! defer {
		(move $($t:tt)*) => {
			let _quard = $crate::scope_guard::__private::ScopeGuard::new((), move |_| { $($t)* });
		};
		($($t:tt)*) => {
			let _quard = $crate::scope_guard::__private::ScopeGuard::new((), |_| { $($t)* });
		};
	}

	pub mod __private {
		pub use super::ScopeGuard;
	}

	// pub(crate) use defer;
}

#[cfg(test)]
mod tests {
	extern crate std;
	use std::println;

	#[test]
	fn test() {
		if cfg!(platform_apple) {
			println!("Apple platform");
		} else if cfg!(platform_windows) {
			println!("Windows platform");
		} else if cfg!(platform_android) {
			println!("Android platform");
		} else {
			println!("Unknown platform");
		}
	}
}
