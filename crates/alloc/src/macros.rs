#[cfg(not(no_global_oom_handling))]
#[macro_export]
macro_rules! vec {
    [in $alloc:expr $(;)?] => (
        $crate::vec::Vec::new_in($alloc)
    );
    [in $alloc:expr; $elem:expr; $n:expr] => (
        $crate::vec::from_elem_in($elem, $n, $alloc)
    );
    [in $alloc:expr; $($x:expr),+ $(,)?] => (
        $crate::boxed::Box::<[_]>::into_vec(
            $crate::boxed::Box::slice(
                $crate::boxed::Box::new_in([$($x),+], $alloc)
            )
        )
    );
    [] => (
        $crate::vec::Vec::new()
    );
    [$elem:expr; $n:expr] => (
        $crate::vec::from_elem($elem, $n)
    );
    [$($x:expr),+ $(,)?] => (
        $crate::boxed::Box::<[_]>::into_vec(
            $crate::boxed::Box::slice(
                $crate::boxed::Box::new([$($x),+])
            )
        )
        // <[_]>::into_vec(
        //     // This rustc_box is not required, but it produces a dramatic improvement in compile
        //     // time when constructing arrays with many elements.
        //     #[rustc_box]
        //     $crate::boxed::Box::new([$($x),+])
        // )
    );
}

/// Like the [`format!`] macro, but for creating [`saga_alloc::string::String`]s.
///
/// [`format!`]: https://doc.rust-lang.org/std/macro.format.html
/// [`saga_alloc::string::String`]: string/struct.String.html
///
/// # Examples
///
/// ```
/// use saga_alloc::allocator::FixedSizeAllocator;
///
/// let alloc = FixedSizeAllocator<u8, 100>::new();
///
/// let who = "World";
/// let s = saga_alloc::format!(in &alloc, "Hello, {}!", who);
/// assert_eq!(s, "Hello, World!")
/// ```
#[macro_export]
macro_rules! format {
	(in $alloc:expr, $($arg:tt)*) => {
        $crate::fmt::format_in(format_args!($($arg)*), $alloc)
    };
    ($($arg:tt)*) => {
        $crate::fmt::format(format_args!($($arg)*))
    }
}

/// Helper macro to cast a `Box<T>` to a `Box<U>`.
/// This is needed because CoerceUnsized is not yet stable.
#[macro_export]
macro_rules! coerce_unsized {
	(Box::<$cast:ty>::new($value:expr)) => {{
		let boxed = Box::new($value);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	(Box::new($value:expr)) => {{
		let boxed = Box::new($value);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::from_raw_in(ptr, alloc) }
	}};
	(Box::<$cast:ty, _>::new($value:expr, $alloc:expr)) => {{
		let boxed = Box::new_in($value, $alloc);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	(Box::new_in($value:expr, $alloc:expr)) => {{
		let boxed = Box::new_in($value, $alloc);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::from_raw_in(ptr, alloc) }
	}};
	(Arc::<$cast:ty>::new($value:expr)) => {{
		let arc = Arc::new($value);
		let (ptr, alloc) = $crate::sync::Arc::into_raw_with_allocator(arc);
		unsafe { $crate::sync::Arc::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	(Arc::new($value:expr)) => {{
		let arc = Arc::new($value);
		let (ptr, alloc) = $crate::sync::Arc::into_raw_with_allocator(arc);
		unsafe { $crate::sync::Arc::from_raw_in(ptr, alloc) }
	}};
	(Arc::<$cast:ty, _>::new($value:expr, $alloc:expr)) => {{
		let arc = Arc::new_in($value, $alloc);
		let (ptr, alloc) = $crate::sync::Arc::into_raw_with_allocator(arc);
		unsafe { $crate::sync::Arc::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	(Arc::new_in($value:expr, $alloc:expr)) => {{
		let arc = Arc::new_in($value, $alloc);
		let (ptr, alloc) = $crate::sync::Arc::into_raw_with_allocator(arc);
		unsafe { $crate::sync::Arc::from_raw_in(ptr, alloc) }
	}};
	($value:expr) => {{
		let (ptr, alloc) = $crate::sync::Arc::into_raw_with_allocator($value);
		unsafe { $crate::sync::Arc::from_raw_in(ptr, alloc) }
	}};
	($value:expr; Arc<[$cast:ty]>) => {{
		let (ptr, alloc) = $crate::sync::Arc::into_raw_with_allocator($value);
		unsafe {
			$crate::sync::Arc::<[$cast], _>::from_raw_in(
				core::ptr::slice_from_raw_parts_mut(ptr as *mut $cast, 0),
				alloc,
			)
		}
	}};
	($value:expr; Arc<dyn $cast:ty>) => {{
		let (ptr, alloc) = $crate::sync::Arc::into_raw_with_allocator($value);
		unsafe { $crate::sync::Arc::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	($boxed:expr) => {{
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator($boxed);
		unsafe { $crate::boxed::Box::from_raw_in(ptr, alloc) }
	}};
	($boxed:expr; $cast:ty) => {{
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator($boxed);
		unsafe { $crate::boxed::Box::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
}

#[macro_export]
macro_rules! cast_dyn {
	(Box::<$cast:ty>::new($value:expr)) => {{
		let boxed = Box::new($value);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	(Box::new($value:expr)) => {{
		let boxed = Box::new($value);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::<_, _>::from_raw_in(ptr, alloc) }
	}};
	(Box::<$cast:ty, _>::new_in($value:expr, $alloc:expr)) => {{
		let boxed = Box::new_in($value, $alloc);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	(Box::new_in($value:expr, $alloc:expr)) => {{
		let boxed = Box::new_in($value, $alloc);
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator(boxed);
		unsafe { $crate::boxed::Box::<_, _>::from_raw_in(ptr, alloc) }
	}};
	($value:expr => Rc<dyn $cast:ty>) => {{
		let rc = Rc::new($value);
		let (ptr, alloc) = $crate::rc::Rc::into_raw_with_allocator(rc);
		unsafe { $crate::rc::Rc::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	($boxed:expr) => {{
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator($boxed);
		unsafe { $crate::boxed::Box::<_, _>::from_raw_in(ptr, alloc) }
	}};
	($boxed:expr => Box<dyn $cast:ty>) => {{
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator($boxed);
		unsafe { $crate::boxed::Box::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
	($boxed:expr => Box<[$cast:ty]>) => {{
		let (ptr, alloc) = $crate::boxed::Box::into_raw_with_allocator($boxed);
		unsafe {
			$crate::boxed::Box::<[$cast], _>::from_raw_in(
				core::ptr::slice_from_raw_parts_mut(ptr as *mut $cast, 0),
				alloc,
			)
		}
	}};
	($rc:expr => Rc<[$cast:ty]>) => {{
		let (ptr, alloc) = $crate::rc::Rc::into_raw_with_allocator($rc);
		unsafe {
			$crate::rc::Rc::<[$cast], _>::from_raw_in(core::ptr::slice_from_raw_parts_mut(ptr as *mut $cast, 0), alloc)
		}
	}};
	($rc:expr => Rc<dyn $cast:ty>) => {{
		let (ptr, alloc) = $crate::rc::Rc::into_raw_with_allocator($rc);
		unsafe { $crate::rc::Rc::<$cast, _>::from_raw_in(ptr as *mut $cast, alloc) }
	}};
}

pub use cast_dyn;
pub use cast_dyn as dyn_cast;
