pub use threading::{Local, Policy as ThreadingPolicy, ThreadSafe};

pub use growth::{
	Direction as GrowthDirection,
	Exponential as ExponentialGrowth,
	Linear as LinearGrowth,
	None as NoGrowth,
	Policy as GrowthPolicy,
	Policy as Growth,
	dir::{Backward as GrowBackward, Forward as GrowForward},
};

pub mod growth {
	use saga_core::num::NonZeroUsize;

	use super::sealed;
	use crate::allocator::GrowDirection;

	pub trait Policy {
		fn next_size(&self, current_size: usize, required_size: usize) -> Option<NonZeroUsize>;
	}

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct None;
	impl Policy for None {
		fn next_size(&self, _current_size: usize, _required_size: usize) -> Option<NonZeroUsize> { Option::None }
	}

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Linear;
	impl Policy for Linear {
		fn next_size(&self, current_size: usize, required_size: usize) -> Option<NonZeroUsize> {
			NonZeroUsize::new(current_size.saturating_add(required_size))
		}
	}

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Exponential;
	impl Policy for Exponential {
		fn next_size(&self, current_size: usize, required_size: usize) -> Option<NonZeroUsize> {
			NonZeroUsize::new(current_size.saturating_mul(2).max(required_size))
		}
	}

	impl<F: Fn(usize, usize) -> Option<NonZeroUsize>> Policy for F {
		fn next_size(&self, current_size: usize, required_size: usize) -> Option<NonZeroUsize> {
			(self)(current_size, required_size)
		}
	}

	pub trait Direction: sealed::Sealed {
		const DIRECTION: GrowDirection;
	}

	pub mod dir {
		use super::*;

		#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct Forward;
		impl sealed::Sealed for Forward {}
		impl Direction for Forward {
			const DIRECTION: GrowDirection = GrowDirection::Forward;
		}

		#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct Backward;
		impl sealed::Sealed for Backward {}
		impl Direction for Backward {
			const DIRECTION: GrowDirection = GrowDirection::Backward;
		}
	}
}

pub mod threading {
	use saga_core::{
		cell::RefCell,
		ops::{Deref, DerefMut},
	};

	use saga_sync::{AtomicPrimitive, SpinMutex, SpinMutexGuard};

	use super::sealed;

	pub trait Policy: sealed::Sealed {
		#[doc = "hidden"]
		type PayLoad;

		#[doc = "hidden"]
		type Target: ?Sized;

		#[doc = "hidden"]
		type Ref<'a>: Deref<Target = Self::Target>
		where
			Self: 'a;
		#[doc = "hidden"]
		type RefMut<'a>: DerefMut<Target = Self::Target>
		where
			Self: 'a;

		#[doc = "hidden"]
		fn borrow(&self) -> Self::Ref<'_>;
		#[doc = "hidden"]
		fn borrow_mut(&self) -> Self::RefMut<'_>;

		fn get_mut(&mut self) -> &mut Self::Target;
	}

	impl<T> sealed::Sealed for RefCell<T> {}
	impl<T> Policy for RefCell<T> {
		type PayLoad = T;
		type Target = T;
		#[rustfmt::skip]
		type Ref<'a> = core::cell::Ref<'a, T> where T: 'a;
		#[rustfmt::skip]
		type RefMut<'a> = core::cell::RefMut<'a, T> where T: 'a;

		fn borrow(&self) -> Self::Ref<'_> { self.borrow() }
		fn borrow_mut(&self) -> Self::RefMut<'_> { self.borrow_mut() }

		fn get_mut(&mut self) -> &mut Self::Target { self.get_mut() }
	}

	impl<T> sealed::Sealed for SpinMutex<T> {}
	impl<T> Policy for SpinMutex<T> {
		type PayLoad = T;
		type Target = T;
		#[rustfmt::skip]
		type Ref<'a> = SpinMutexGuard<'a, T> where T: 'a;
		#[rustfmt::skip]
		type RefMut<'a> = SpinMutexGuard<'a, T> where T: 'a;

		fn borrow(&self) -> Self::Ref<'_> { self.lock() }
		fn borrow_mut(&self) -> Self::RefMut<'_> { self.lock() }

		fn get_mut(&mut self) -> &mut Self::Target { self.get_mut() }
	}

	pub struct Local<T = ()> {
		state: T,
	}

	impl<T> Local<T> {
		pub fn new(inner: T) -> Self { Self { state: inner } }
	}

	impl<T> Local<T> {
		pub fn inner(&self) -> &T { &self.state }

		pub fn into_inner(self) -> T { self.state }
	}

	impl<T> sealed::Sealed for Local<T> {}

	impl<T> Policy for Local<RefCell<T>> {
		type PayLoad = T;
		type Target = T;
		#[rustfmt::skip]
		type Ref<'a> = core::cell::Ref<'a, T> where T: 'a;
		#[rustfmt::skip]
		type RefMut<'a> = core::cell::RefMut<'a, T> where T: 'a;

		fn borrow(&self) -> Self::Ref<'_> { self.state.borrow() }
		fn borrow_mut(&self) -> Self::RefMut<'_> { self.state.borrow_mut() }

		fn get_mut(&mut self) -> &mut Self::Target { self.state.get_mut() }
	}

	impl<T> Deref for Local<T> {
		type Target = T;

		fn deref(&self) -> &Self::Target { &self.state }
	}

	impl<T> DerefMut for Local<T> {
		fn deref_mut(&mut self) -> &mut Self::Target { &mut self.state }
	}

	pub struct ThreadSafe<T = ()> {
		state: T,
	}

	impl<T: Sync> ThreadSafe<T> {
		pub fn new(inner: T) -> Self { Self { state: inner } }
	}

	impl<T> ThreadSafe<T> {
		pub fn inner(&self) -> &T { &self.state }

		pub fn into_inner(self) -> T { self.state }
	}

	impl<T> sealed::Sealed for ThreadSafe<T> {}

	impl<T: Policy> Policy for ThreadSafe<T> {
		type PayLoad = T::PayLoad;
		type Target = T::Target;
		type Ref<'a>
			= T::Ref<'a>
		where
			T: 'a;
		type RefMut<'a>
			= T::RefMut<'a>
		where
			T: 'a;

		fn borrow(&self) -> Self::Ref<'_> { self.state.borrow() }
		fn borrow_mut(&self) -> Self::RefMut<'_> { self.state.borrow_mut() }

		fn get_mut(&mut self) -> &mut Self::Target { self.state.get_mut() }
	}

	impl<T> Deref for ThreadSafe<T> {
		type Target = T;

		fn deref(&self) -> &Self::Target { &self.state }
	}

	impl<T> DerefMut for ThreadSafe<T> {
		fn deref_mut(&mut self) -> &mut Self::Target { &mut self.state }
	}

	pub type NotSend = Local;
	pub type Send = ThreadSafe;

	pub trait WithPolicy<P: Policy> {}

	pub trait Policies {
		type Local;
		type ThreadSafe: Sync;
	}

	pub enum Threading<P: Policies> {
		Local(P::Local),
		ThreadSafe(P::ThreadSafe),
	}
}

pub(crate) mod sealed {
	pub trait Sealed {}
}
