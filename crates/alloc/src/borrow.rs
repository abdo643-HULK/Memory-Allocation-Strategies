#[cfg(not(no_global_oom_handling))]
use saga_core::ops::{Add, AddAssign};
use saga_core::{
	borrow::Borrow,
	cmp::Ordering,
	fmt,
	hash::{Hash, Hasher},
	ops::Deref,
};

#[cfg(not(no_global_oom_handling))]
use crate::string::String;
use crate::{Allocator, allocator::Global};

use Cow::*;

pub trait ToOwnedIn {
	/// The resulting type after obtaining ownership.
	type Owned<A: Allocator>: Borrow<Self>;

	/// Creates owned data from borrowed data, usually by cloning.
	///
	/// # Examples
	///
	/// Basic usage:
	///
	/// ```
	/// let s: &str = "a";
	/// let ss: String = s.to_owned();
	///
	/// let v: &[i32] = &[1, 2];
	/// let vv: Vec<i32> = v.to_owned();
	/// ```
	#[must_use = "cloning is often expensive and is not expected to have side effects"]
	// #[cfg_attr(not(test), rustc_diagnostic_item = "to_owned_method")]
	fn to_owned_in<A: Allocator>(&self, alloc: A) -> Self::Owned<A>;

	#[inline]
	fn to_owned(&self) -> Self::Owned<Global> { self.to_owned_in(Global) }

	/// Uses borrowed data to replace owned data, usually by cloning.
	///
	/// This is borrow-generalized version of [`Clone::clone_from`].
	///
	/// # Examples
	///
	/// Basic usage:
	///
	/// ```
	/// let mut s: String = String::new();
	/// "hello".clone_into(&mut s);
	///
	/// let mut v: Vec<i32> = Vec::new();
	/// [1, 2][..].clone_into(&mut v);
	/// ```
	fn clone_into_in<A: Allocator>(&self, target: &mut Self::Owned<A>, alloc: A) { *target = self.to_owned_in(alloc); }
}

impl<T> ToOwnedIn for T
where
	T: Clone,
{
	type Owned<A: Allocator> = T;

	fn to_owned_in<A: Allocator>(&self, _alloc: A) -> Self::Owned<A> { self.clone() }

	fn clone_into_in<A: Allocator>(&self, target: &mut Self::Owned<A>, _alloc: A) { target.clone_from(self); }
}

// #[cfg_attr(not(test), rustc_diagnostic_item = "Cow")]
pub enum Cow<'a, B: ?Sized + 'a, A: Allocator = Global>
where
	B: ToOwnedIn,
{
	/// Borrowed data.
	Borrowed(&'a B),

	/// Owned data.
	Owned(<B as ToOwnedIn>::Owned<A>),
}

impl<B: ?Sized + ToOwnedIn> Cow<'_, B> {
	pub fn into_owned(self) -> <B as ToOwnedIn>::Owned<Global> { self.into_owned_in(Global) }
}

impl<B: ?Sized + ToOwnedIn, A: Allocator + Default> Cow<'_, B, A> {
	pub fn to_mut(&mut self) -> &mut <B as ToOwnedIn>::Owned<A> { Self::to_mut_in(self, A::default()) }
}

impl<B: ?Sized + ToOwnedIn, A: Allocator> Cow<'_, B, A> {
	// pub fn allocator(&self) -> Option<&A> {
	// 	match self {
	// 		Borrowed(_) => None,
	// 		Owned(owned) => owned.borrow().allocator(),
	// 	}
	// }

	pub fn try_into_owned(self) -> Result<<B as ToOwnedIn>::Owned<A>, Self> {
		match self {
			Borrowed(borrowed) => Err(Borrowed(borrowed)),
			Owned(owned) => Ok(owned),
		}
	}

	pub fn into_owned_in(self, alloc: A) -> <B as ToOwnedIn>::Owned<A> {
		match self {
			Borrowed(borrowed) => borrowed.to_owned_in(alloc),
			Owned(owned) => owned,
		}
	}

	pub fn to_mut_in(&mut self, alloc: A) -> &mut <B as ToOwnedIn>::Owned<A> {
		match *self {
			Borrowed(borrowed) => {
				*self = Owned(borrowed.to_owned_in(alloc));
				match *self {
					Borrowed(..) => unreachable!(),
					Owned(ref mut owned) => owned,
				}
			},
			Owned(ref mut owned) => owned,
		}
	}
}

impl<B: ?Sized + ToOwnedIn, A: Allocator> Deref for Cow<'_, B, A>
where
	B::Owned<A>: Borrow<B>,
{
	type Target = B;

	fn deref(&self) -> &B {
		match *self {
			Borrowed(borrowed) => borrowed,
			Owned(ref owned) => owned.borrow(),
		}
	}
}

// `Cow<'_, T>` can only implement `DerefPure` if `<T::Owned as Borrow<T>>` (and `BorrowMut<T>`) is trusted.
// For now, we restrict `DerefPure for Cow<T>` to `T: Sized` (`T as Borrow<T>` is trusted),
// `str` (`String as Borrow<str>` is trusted) and `[T]` (`Vec<T> as Borrow<[T]>` is trusted).
// In the future, a `BorrowPure<T>` trait analogous to `DerefPure` might generalize this.
#[cfg(feature = "nightly")]
unsafe impl<T: Clone, A: Allocator> DerefPure for Cow<'_, T, A> {}
#[cfg(not(no_global_oom_handling))]
#[cfg(feature = "nightly")]
unsafe impl<A: Allocator> DerefPure for Cow<'_, str, A> {}
#[cfg(not(no_global_oom_handling))]
#[cfg(feature = "nightly")]
unsafe impl<T: Clone, A: Allocator> DerefPure for Cow<'_, [T], A> {}

impl<B: ?Sized + ToOwnedIn, A: Allocator + Default> Clone for Cow<'_, B, A> {
	fn clone(&self) -> Self {
		match *self {
			Borrowed(b) => Borrowed(b),
			Owned(ref o) => {
				let b: &B = o.borrow();
				Owned(b.to_owned_in(A::default()))
			},
		}
	}

	fn clone_from(&mut self, source: &Self) {
		match (self, source) {
			(&mut Owned(ref mut dest), Owned(o)) => o.borrow().clone_into_in(dest, A::default()),
			(t, s) => *t = s.clone(),
		}
	}
}

impl<B: ?Sized, A: Allocator> Eq for Cow<'_, B, A> where B: Eq + ToOwnedIn {}

impl<B: ?Sized, A: Allocator> Ord for Cow<'_, B, A>
where
	B: Ord + ToOwnedIn,
{
	#[inline]
	fn cmp(&self, other: &Self) -> Ordering { Ord::cmp(&**self, &**other) }
}

impl<'a, 'b, B: ?Sized, C: ?Sized, A1: Allocator, A2: Allocator> PartialEq<Cow<'b, C, A1>> for Cow<'a, B, A2>
where
	B: PartialEq<C> + ToOwnedIn,
	C: ToOwnedIn,
{
	#[inline]
	fn eq(&self, other: &Cow<'b, C, A1>) -> bool { PartialEq::eq(&**self, &**other) }
}

impl<'a, B: ?Sized, A: Allocator> PartialOrd for Cow<'a, B, A>
where
	B: PartialOrd + ToOwnedIn,
{
	#[inline]
	fn partial_cmp(&self, other: &Cow<'a, B, A>) -> Option<Ordering> { PartialOrd::partial_cmp(&**self, &**other) }
}

impl<B: ?Sized, A: Allocator> fmt::Debug for Cow<'_, B, A>
where
	B: fmt::Debug + ToOwnedIn<Owned<A>: fmt::Debug>,
{
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match *self {
			Borrowed(ref b) => fmt::Debug::fmt(b, f),
			Owned(ref o) => fmt::Debug::fmt(o, f),
		}
	}
}

impl<B: ?Sized, A: Allocator> fmt::Display for Cow<'_, B, A>
where
	B: fmt::Display + ToOwnedIn<Owned<A>: fmt::Display>,
{
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match *self {
			Borrowed(ref b) => fmt::Display::fmt(b, f),
			Owned(ref o) => fmt::Display::fmt(o, f),
		}
	}
}

impl<B: ?Sized, A: Allocator> Default for Cow<'_, B, A>
where
	B: ToOwnedIn<Owned<A>: Default>,
	A: Default,
{
	/// Creates an owned Cow<'a, B> with the default value for the contained owned value.
	fn default() -> Self { Owned(<B as ToOwnedIn>::Owned::default()) }
}

impl<B: ?Sized> Hash for Cow<'_, B>
where
	B: Hash + ToOwnedIn,
{
	#[inline]
	fn hash<H: Hasher>(&self, state: &mut H) { Hash::hash(&**self, state) }
}

impl<T: ?Sized + ToOwnedIn, A: Allocator> AsRef<T> for Cow<'_, T, A> {
	fn as_ref(&self) -> &T { self }
}

#[cfg(not(no_global_oom_handling))]
impl<'a, A: Allocator + Default> Add<&'a str> for Cow<'a, str, A> {
	type Output = Cow<'a, str, A>;

	#[inline]
	fn add(mut self, rhs: &'a str) -> Self::Output {
		self += rhs;
		self
	}
}

#[cfg(not(no_global_oom_handling))]
impl<'a, A: Allocator + Default> Add<Cow<'a, str, A>> for Cow<'a, str, A> {
	type Output = Self;

	#[inline]
	fn add(mut self, rhs: Cow<'a, str, A>) -> Self::Output {
		self += rhs;
		self
	}
}

#[cfg(not(no_global_oom_handling))]
impl<'a, A: Allocator + Default> AddAssign<&'a str> for Cow<'a, str, A> {
	fn add_assign(&mut self, rhs: &'a str) {
		if self.is_empty() {
			*self = Cow::Borrowed(rhs)
		} else if !rhs.is_empty() {
			if let Cow::Borrowed(lhs) = *self {
				let mut s = String::with_capacity_in(lhs.len() + rhs.len(), A::default());
				s.push_str(lhs);
				*self = Cow::Owned(s);
			}
			self.to_mut().push_str(rhs);
		}
	}
}

#[cfg(not(no_global_oom_handling))]
impl<'a, A: Allocator + Default> AddAssign<Cow<'a, str, A>> for Cow<'a, str, A> {
	fn add_assign(&mut self, rhs: Cow<'a, str, A>) {
		if self.is_empty() {
			*self = rhs
		} else if !rhs.is_empty() {
			if let Cow::Borrowed(lhs) = *self {
				let mut s = String::with_capacity_in(lhs.len() + rhs.len(), A::default());
				s.push_str(lhs);
				*self = Cow::Owned(s);
			}
			self.to_mut().push_str(&rhs);
		}
	}
}
