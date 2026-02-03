// https://docs.rs/allocandrescu/latest/allocandrescu/trait.Allocandrescu.html

pub mod affix;
pub mod bucketizer;
pub mod fallback;
pub mod fuse;
pub mod logging;
pub mod marker;
pub mod mutex;
pub mod quantizer;
pub mod segregator;
pub mod stats_collector;
pub mod zeroed;

use saga_core::{alloc::Layout, fmt::Display, num::NonZero, ptr::NonNull};

use saga_core::alloc::{AllocError, Allocator, Global};

#[cfg(any(feature = "std", test))]
pub use self::mutex::MutexAllocator;
pub use self::{
	affix::AffixAllocator,
	bucketizer::{Bucketizer, calculate_buckets},
	fallback::Fallback,
	fuse::Fuse,
	logging::{LoggingAllocator, log_level},
	marker::{Markable, Marker, MarkerAllocator},
	quantizer::Quantizer,
	segregator::{Segregator, ThresholdSegregator},
	zeroed::ZeroedAllocator,
};
use crate::{
	Owning,
	Resettable,
	Usage,
	allocator::{Managed, ResetHint, Unsupported},
	delegate_owning,
	delegate_resettable,
	delegate_usage,
};

pub trait Combinator: Sized {
	#[inline]
	fn named(self, name: &str) -> Named<'_, Self> { Named { allocator: self, name } }

	#[inline]
	fn affix<P>(self, policy: P) -> AffixAllocator<Self, P> { AffixAllocator::with_policy(self, policy) }

	#[inline]
	fn logging<S, F>(self, target: Option<&str>) -> LoggingAllocator<'_, Self, S, F> {
		match target {
			None => LoggingAllocator::new(self),
			Some(target) => LoggingAllocator::with_target(self, target),
		}
	}

	#[inline]
	fn fused(self) -> Fuse<Self> { Fuse::new(self) }

	/// Returns a new allocator that uses the primary allocator for allocations
	/// and falls back to the secondary allocator if the primary fails.
	#[inline]
	fn with_fallback<S>(self, fallback: S) -> Fallback<Self, S>
// Self: Owning
	{
		Fallback::new(self, fallback)
	}

	#[inline]
	fn to_fallback<P>(self, primary: P) -> Fallback<P, Self>
// Self: Owning,
	{
		Fallback::new(primary, self)
	}

	/// Returns a new allocator that segregates allocations based on a filter function.
	#[inline]
	fn segregate<S, F>(self, secondary: S, selector: F) -> Segregator<Self, S, F>
// where
		// F: Fn(Layout) -> bool,
	{
		Segregator::new(self, secondary, selector)
	}

	#[inline]
	fn threshold_segregate<const THRESHOLD: usize, S>(self, secondary: S) -> ThresholdSegregator<THRESHOLD, Self, S> {
		Segregator::threshold(self, secondary)
	}

	#[inline]
	fn markerable(self) -> MarkerAllocator<Self> { MarkerAllocator::new(self) }

	#[cfg(any(feature = "std", test))]
	#[inline]
	fn mutex(self) -> MutexAllocator<Self> { MutexAllocator::new(self) }
}

impl<A: Allocator> Combinator for A {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Named<'a, A> {
	pub allocator: A,
	pub name: &'a str,
}

impl<'a, A> Named<'a, A> {
	#[inline]
	pub const fn new(allocator: A, name: &'a str) -> Named<'a, A> { Named { allocator, name } }

	#[inline]
	pub const fn name(&self) -> &str { self.name }

	#[inline]
	pub const fn allocator(&self) -> &A { &self.allocator }
}

unsafe impl<'a, A: Allocator> Allocator for Named<'a, A> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocator.allocate(layout) }

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator.allocate_zeroed(layout)
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.allocator.deallocate(ptr, layout) } }

	#[inline]
	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.allocator.resize(ptr, layout, new_size) }
	}

	#[inline]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.allocator.resize_zeroed(ptr, layout, new_size) }
	}

	#[inline]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.allocator.reallocate(ptr, old_layout, new_layout) }
	}

	#[inline]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.allocator.reallocate_zeroed(ptr, old_layout, new_layout) }
	}
}

unsafe impl<A: Managed> Managed for Named<'_, A> {}

impl<A: Resettable> Resettable for Named<'_, A> {
	delegate_resettable!(allocator);
}

impl<A: Markable> Markable for Named<'_, A> {
	type Marker = A::Marker;

	fn create_marker(&self) -> Self::Marker { self.allocator.create_marker() }

	unsafe fn reset_to_marker(&self, marker: Self::Marker) { unsafe { self.allocator.reset_to_marker(marker) } }
}

impl<A: Usage> Usage for Named<'_, A> {
	delegate_usage!(allocator);
}

impl<A: Owning> Owning for Named<'_, A> {
	delegate_owning!(allocator);
}

impl<A> Display for Named<'_, A> {
	#[inline]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "{}", self.name) }
}

pub(crate) unsafe fn cross_allocator_reallocation(
	from_deallocate: impl FnOnce(NonNull<u8>, Layout),
	to_allocate: impl FnOnce(bool) -> Result<NonNull<[u8]>, AllocError>,
	ptr: NonNull<u8>,
	old_layout: Layout,
	new_layout: Layout,
	zeroed: bool,
) -> Result<NonNull<[u8]>, AllocError> {
	let new_ptr = to_allocate(zeroed)?;

	debug_assert!(new_ptr.len() >= new_layout.size());

	unsafe {
		new_ptr
			.cast::<u8>()
			.copy_from_nonoverlapping(ptr, old_layout.size().min(new_layout.size()));

		from_deallocate(ptr, old_layout);
	}

	Ok(new_ptr)
}

#[cfg(test)]
mod tests {
	use crate::{
		Global,
		allocator::{
			FixedSizeAllocator,
			building_blocks::{
				cascading::Cascading,
				free_list::{FreeList as FreeListAllocator, UnboundedFreeList},
			},
			combinator::segregator::ThresholdSegregator,
		},
		segregator_type,
	};

	use super::*;

	type Heap = Global;
	// type FList<A> = Freelist<Mallocator, 0, UNBOUNDED>;
	type FList = UnboundedFreeList<Global, 0>;

	type A = ThresholdSegregator<
		8,
		FreeListAllocator<Global, 0, 8>,
		ThresholdSegregator<
			128,
			bucket!(in FList, 1, 128, 16),
			ThresholdSegregator<
				256,
				bucket!(in FList, 129, 256, 32),
				ThresholdSegregator<
					512,
					bucket!(in FList, 257, 512, 64),
					ThresholdSegregator<
						1024,
						bucket!(in FList, 513, 1024, 128),
						ThresholdSegregator<
							2048,
							bucket!(in FList, 1025, 2048, 256),
							ThresholdSegregator<
								3584,
								bucket!(in FList, 2049, 3584, 512),
								ThresholdSegregator<{ 4072 * 1024 }, Cascading<Global>, Global>,
							>,
						>,
					>,
				>,
			>,
		>,
	>;

	const _ASSERT_IMPL_DEFAUTL: () = {
		static_assertions::assert_impl_all!(FList: Default);
		static_assertions::assert_impl_all!(ThresholdSegregator<8, FreeListAllocator<Global, 0, 8>, Global>: Default);
		static_assertions::assert_impl_all!(Cascading<Heap>: Default);
		static_assertions::assert_impl_all!(A: Default);
	};

	use crate::bucket;

	type A2 = segregator_type! {
		8 => FreeListAllocator<Global, 0, 8>,
		128 => bucket!(in FList, 1, 128, 16),
		256 => bucket!(in FList, 129, 256, 32),
		512 => bucket!(in FList, 257, 512, 64),
		1024 => bucket!(in FList, 513, 1024, 128),
		2048 => bucket!(in FList, 1025, 2048, 256),
		3584 => bucket!(in FList, 2049, 3584, 512),
		{ 4072 * 1024 } => Cascading<Heap>,
		_ => Global
	};

	static_assertions::assert_type_eq_all!(A, A2);

	#[test]
	fn test_fallback_allocator() {
		let primary = unsafe { FixedSizeAllocator::<1024>::new() };
		let fallback = (&primary).with_fallback(Global);

		let alloc = fallback.allocate(Layout::from_size_align(100, 1).unwrap());
		assert_eq!(alloc.is_ok(), true);
		assert_eq!(
			primary.owns(alloc.unwrap().cast::<u8>(), Layout::from_size_align(100, 1).unwrap()),
			true
		);
	}

	#[test]
	fn test_segregator_allocator() {
		let segregator = unsafe { FixedSizeAllocator::<1024>::new() }
			.named("FixedSizeAllocator<1024>")
			.threshold_segregate::<128, _>(Global.named("Global"));
		segregator.allocate(Layout::from_size_align(100, 1).unwrap()).unwrap();

		assert_eq!(segregator.primary.name, "FixedSizeAllocator<1024>");
		assert_eq!(segregator.secondary.name, "Global");
	}
}
