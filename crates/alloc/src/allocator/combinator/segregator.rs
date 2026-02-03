use saga_core::{
	alloc::Layout,
	num::NonZero,
	ops::{Deref, DerefMut},
	ptr::NonNull,
};

use saga_core::alloc::{AllocError, Allocator};

use crate::{
	allocator::{Owning, Resettable, Usage},
	delegate_owning,
	delegate_resettable,
	delegate_usage,
};

pub type ThresholdSegregator<const THRESHOLD: usize, Small, Large> =
	Segregator<Small, Large, ThresholdSelector<THRESHOLD>>;

/// Macro for creating multi-threshold segregators
///
/// ```ignore
/// let alloc = segregator! {
///     64 => SmallAllocator::new(),
///     512 => MediumAllocator::new(),
///     4096 => LargeAllocator::new(),
///     _ => HugeAllocator::new()
/// };
/// ```
///
#[macro_export]
macro_rules! segregator {
    // Base case: only fallback allocator left
    (_ => $fallback:expr) => { $fallback };
    // Recursive case: threshold + allocator + rest
    ($threshold:expr => $alloc:expr, $($rest:tt)*) => {
        $crate::allocator::combinator::ThresholdSegregator::<$threshold, _, _,>::new(
            $alloc,
            segregator!($($rest)*)
        )
    };
}

/// Type-level version of segregator macro for type aliases
///
/// # Syntax
/// ```ignore
/// segregator_type! {
///     threshold1 => Allocator1,
///     threshold2 => Allocator2,
///     threshold3 => Allocator3,
///     _ => FallbackAllocator
/// }
/// ```
///
/// # Example
/// Requests for n1 bytes or less → A1
/// Requests for n1+1 to n2 bytes → A2
/// Requests for n2+1 to n3 bytes → A3
/// Requests for more than n3 bytes → A4
///
///
/// # Example
/// ```ignore
/// type MyAllocator = segregator_type! {
///     64 => SmallAllocator,
///     512 => MediumAllocator,
///     4096 => LargeAllocator,
///     _ => HugeAllocator
/// };
/// ```
/// This expands to nested binary segregators:
/// ```ignore
/// ThresholdSegregator<
///     64
///     SmallAllocator,
///     ThresholdSegregator<
///         512
///         MediumAllocator,
///         ThresholdSegregator<
///             4096
///             LargeAllocator,
///             HugeAllocator,
///         >,
///     >,
/// >
/// ```
#[macro_export]
macro_rules! segregator_type {
	{ $threshold:expr => $alloc:ty, $($rest:tt)* } => {
		$crate::__segregator_impl!($threshold => $alloc, $($rest)*)
    };
}

/// Internal segregator implementation
#[doc(hidden)]
#[macro_export]
macro_rules! __segregator_impl {
    // Base case: just the fallback
    (_ => $fallback:ty) => { $fallback };
    // Recursive case: threshold + allocator + rest
    ($threshold:expr => $alloc:ty, $($rest:tt)*) => {
         $crate::allocator::combinator::ThresholdSegregator<
			$threshold,
            $alloc,
            $crate::__segregator_impl!($($rest)*),
        >
    };
}

pub trait Selector {
	fn should_use_primary(&self, layout: Layout) -> bool;
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ThresholdSelector<const THRESHOLD: usize>;

impl<const THRESHOLD: usize> Selector for ThresholdSelector<THRESHOLD> {
	#[inline(always)]
	fn should_use_primary(&self, layout: Layout) -> bool { layout.size() <= THRESHOLD }
}

impl<F: Fn(Layout) -> bool> Selector for F {
	#[inline(always)]
	fn should_use_primary(&self, layout: Layout) -> bool { self(layout) }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Segregator<Primary, Secondary, F> {
	pub primary: Primary,
	pub secondary: Secondary,
	pub selector: F,
}

impl<const THRESHOLD: usize, P, S> Segregator<P, S, ThresholdSelector<THRESHOLD>> {
	#[inline(always)]
	pub const fn threshold(primary: P, secondary: S) -> ThresholdSegregator<THRESHOLD, P, S> {
		ThresholdSegregator::new(primary, secondary, ThresholdSelector::<THRESHOLD>)
	}
}

impl<P, S, F> Segregator<P, S, F> {
	pub const fn new(primary: P, secondary: S, selector: F) -> Self {
		Self {
			primary,
			secondary,
			selector,
		}
	}

	#[inline(always)]
	pub fn into_parts(self) -> (P, S, F) { (self.primary, self.secondary, self.selector) }
}

impl<P: Allocator + Owning, S: Allocator, F: Selector> Segregator<P, S, F> {
	pub fn allocator_for(&self, layout: Layout) -> &dyn Allocator {
		match self.selector.should_use_primary(layout) {
			true => &self.primary,
			false => &self.secondary,
		}
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		match (
			self.selector.should_use_primary(old_layout),
			self.selector.should_use_primary(new_layout),
		) {
			(true, true) => match zeroed {
				true => unsafe { self.primary.reallocate_zeroed(ptr, old_layout, new_layout) },
				false => unsafe { self.primary.reallocate(ptr, old_layout, new_layout) },
			},
			(false, false) => match zeroed {
				true => unsafe { self.secondary.reallocate_zeroed(ptr, old_layout, new_layout) },
				false => unsafe { self.secondary.reallocate(ptr, old_layout, new_layout) },
			},
			_ => todo!("allocate a new block and copy data"),
		}
	}
}

unsafe impl<P: Allocator + Owning, S: Allocator, F: Selector> Allocator for Segregator<P, S, F> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		match self.selector.should_use_primary(layout) {
			true => self.primary.allocate(layout),
			false => self.secondary.allocate(layout),
		}
	}

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		match self.selector.should_use_primary(layout) {
			true => self.primary.allocate_zeroed(layout),
			false => self.secondary.allocate_zeroed(layout),
		}
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		match self.selector.should_use_primary(layout) {
			true => unsafe { self.primary.deallocate(ptr, layout) },
			false => unsafe { self.secondary.deallocate(ptr, layout) },
		}
	}

	#[inline]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, false) }
	}

	#[inline]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, true) }
	}

	#[inline]
	unsafe fn resize(&self, ptr: NonNull<u8>, old_layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		match self.selector.should_use_primary(old_layout) {
			true => unsafe { self.primary.resize(ptr, old_layout, new_size) },
			false => unsafe { self.secondary.resize(ptr, old_layout, new_size) },
		}
	}

	#[inline]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		match self.selector.should_use_primary(layout) {
			true => unsafe { self.primary.resize_zeroed(ptr, layout, new_size) },
			false => unsafe { self.secondary.resize_zeroed(ptr, layout, new_size) },
		}
	}
}

impl<P: Resettable, S: Resettable, F> Resettable for Segregator<P, S, F> {
	delegate_resettable!(primary, secondary);
}

impl<P: Owning, S: Owning, F> Owning for Segregator<P, S, F> {
	delegate_owning!(primary, secondary);
}

impl<P: Usage, S: Usage, F> Usage for Segregator<P, S, F> {
	delegate_usage!(primary, secondary);
}

// impl<const THRESHOLD: usize, Small: Default, Large: Default> Default for ThresholdSegregator<THRESHOLD, Small, Large> {
// 	fn default() -> Self { Segregator::threshold(Small::default(), Large::default()) }
// }

// pub struct ThresholdSegregator<const THRESHOLD: usize, Small, Large>(Segregator<Small, Large, fn(Layout) -> bool>);

// impl<const THRESHOLD: usize, Small, Large> ThresholdSegregator<THRESHOLD, Small, Large> {
// 	#[inline(always)]
// 	pub fn new(primary: Small, secondary: Large) -> Self { Segregator::threshold(primary, secondary) }

// 	#[inline(always)]
// 	pub const fn primary(&self) -> &Small { self.0.primary() }

// 	#[inline(always)]
// 	pub const fn secondary(&self) -> &Large { self.0.secondary() }

// 	#[inline(always)]
// 	pub const fn threshold(&self) -> usize { THRESHOLD }
// }

// impl<const THRESHOLD: usize, P: Allocator + Owning, S: Allocator> Deref for ThresholdSegregator<THRESHOLD, P, S> {
// 	type Target = Segregator<P, S, fn(Layout) -> bool>;

// 	fn deref(&self) -> &Self::Target { &self.0 }
// }

// impl<const THRESHOLD: usize, P: Allocator + Owning, S: Allocator> DerefMut for ThresholdSegregator<THRESHOLD, P, S> {
// 	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
// }

// impl<const THRESHOLD: usize, Small, Large> Default for ThresholdSegregator<THRESHOLD, Small, Large>
// where
// 	Small: Default,
// 	Large: Default,
// {
// 	#[inline]
// 	fn default() -> Self { Self::new(Small::default(), Large::default()) }
// }
