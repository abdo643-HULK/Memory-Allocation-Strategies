use std::alloc::Layout;

use criterion::black_box;
use glam::{Mat4, Quat, UVec2, UVec3, Vec2, Vec3, Vec3A};
use rand::Rng;
use saga_alloc::{
	Allocator,
	allocator::{
		Arena,
		BorrowedBufferAllocator,
		FixedSizeAllocator,
		Global,
		combinator::{LoggingAllocator, log_level},
		fixed_policies,
	},
	boxed::Box,
	collections::Vec,
};

#[test]
fn test_allocator() {
	const SIZE: usize = Layout::new::<[Player; 4]>().size();
	println!("SIZE: {}", SIZE);
	bench_allocator(
		black_box(LoggingAllocator::<_, log_level::Debug, log_level::Error>::new(unsafe {
			FixedSizeAllocator::<{ Layout::new::<[Player; 10]>().size() }>::new()
		})),
		black_box(LoggingAllocator::<_, log_level::Debug, log_level::Error>::new(unsafe {
			FixedSizeAllocator::<{ Layout::new::<[Item; 400]>().size() }>::new()
		})),
	)
}

pub struct Player {
	position: UVec2,
	health: Health,
	transform: Transform,
	rigidbody: RigidBody,
}

pub struct Item {
	position: UVec2,
	transform: Transform,
}

fn bench_allocator<A: Allocator, A2: Allocator>(player_alloc: A, item_alloc: A2) {
	println!("benchmark started");

	let grid_size = UVec2::new(100, 100);

	let mut players = Vec::<Player, A>::new_in(player_alloc);
	players.push(Player {
		health: Health { health: 100.0 },
		position: UVec2::ZERO,
		transform: Transform {
			translation: Vec3::ZERO,
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
		},
		rigidbody: RigidBody {
			velocity: Vec3::ZERO,
			acceleration: Vec3::ZERO,
		},
	});

	println!("players allocated");

	let mut items = Vec::<Item, A2>::new_in(item_alloc);
	// for _ in 0..100 {
	// 	items.push(Item {
	// 		position: UVec2::ZERO,
	// 		// position: Vec2::new(
	// 		// 	rand::thread_rng().gen_range(0.0..1.0),
	// 		// 	rand::thread_rng().gen_range(0.0..1.0),
	// 		// ),
	// 		transform: Transform {
	// 			translation: Vec3::ZERO,
	// 			rotation: Quat::IDENTITY,
	// 			scale: Vec3::ONE,
	// 		},
	// 	});
	// }

	let mut ticks = 0;
	let mut spawned_items = 0;
	while spawned_items < 100 {
		for player in players.iter_mut() {
			let i = items.iter().position(|item| player.position == item.position);

			if let Some(i) = i {
				items.swap_remove(i);
			}

			if ticks % 5 == 0 && spawned_items < 100 {
				items.push(Item {
					position: UVec2::new((player.position.x + 2).min(grid_size.x), player.position.y),
					transform: Transform {
						translation: Vec3::ZERO,
						rotation: Quat::IDENTITY,
						scale: Vec3::ONE,
					},
				});
				spawned_items += 1;
			}

			player.position.x += 1;
			if player.position.x > grid_size.x {
				player.position.x = 0;
				player.position.y += 1;
			}
		}

		ticks += 1;
	}
}

type ComponentId = u32;

pub trait Component {
	const ID: ComponentId;
	const NAME: &'static str;

	fn name() -> &'static str { std::any::type_name::<Self>() }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
	translation: Vec3,
	rotation: Quat,
	scale: Vec3,
}

impl Component for Transform {
	const ID: ComponentId = 0;
	const NAME: &'static str = "Transform";
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Health {
	health: f32,
}

impl Component for Health {
	const ID: ComponentId = 1;
	const NAME: &'static str = "Health";
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidBody {
	velocity: Vec3,
	acceleration: Vec3,
}

impl Component for RigidBody {
	const ID: ComponentId = 2;
	const NAME: &'static str = "Rigidbody";
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Gravity {
	force: Vec3,
}

impl Component for Gravity {
	const ID: ComponentId = 3;
	const NAME: &'static str = "Gravity";
}
