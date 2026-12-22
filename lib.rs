use ferrite_api::server::prelude::*;

const RADIUS: i32 = 6;
const STEP_TICKS: u32 = 3;
const HOLD_TICKS: u32 = 30;
const MAX_ACTIVE: usize = 8;
const MAX_STORED: usize = 4000;
/// Blocks neither grenade touches.
const SAFE: [&str; 8] = [
    "bedrock", "barrier", "chest", "trapped_chest",
    "barrel", "command_block", "end_portal_frame", "end_portal",
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Black,
    White,
}

struct Grenade {
    owner: Player,
    kind: Kind,
    pos: [f64; 3],
    vel: [f64; 3],
    marker: Option<BlockPos>,
    center: Option<BlockPos>, // set once it detonates
    age: u32,
}

#[derive(Default)]
struct HoleGrenades {
    active: Vec<Grenade>,
    eaten: Vec<BlockState>, // the white hole spits these back out
}

impl ServerMod for HoleGrenades {
    fn init(hooks: &mut ServerHooks<Self>) -> Result<Self, Error> {
        hooks
            .command("blackhole", Self::black)
            .command("whitehole", Self::white)
            .on_tick(Self::tick);
        Ok(Self::default())
    }
}

impl HoleGrenades {
    fn black(&mut self, player: &Player, args: Args) -> CommandResult {
        self.throw(player, args, Kind::Black)
    }

    fn white(&mut self, player: &Player, args: Args) -> CommandResult {
        self.throw(player, args, Kind::White)
    }

    fn throw(&mut self, player: &Player, args: Args, kind: Kind) -> CommandResult {
        let (dx, dz) = match args.word(0) {
            Some("north") => (0.0, -1.0),
            Some("south") => (0.0, 1.0),
            Some("east") => (1.0, 0.0),
            Some("west") => (-1.0, 0.0),
            _ => return reply("Use: /blackhole or /whitehole <north|south|east|west>"),
        };
        if self.active.len() >= MAX_ACTIVE {
            return reply("Too many grenades active");
        }
        let start = player.block_pos();
        self.active.push(Grenade {
            owner: player.clone(),
            kind,
            pos: [
                f64::from(start.x) + 0.5,
                f64::from(start.y) + 1.5,
                f64::from(start.z) + 0.5,
            ],
            vel: [dx * 0.9, 0.45, dz * 0.9],
            marker: None,
            center: None,
            age: 0,
        });
        reply("Grenade out!")
    }

    fn tick(&mut self, _tick: u64) {
        let eaten = &mut self.eaten;
        self.active.retain_mut(|g| match g.center {
            None => {
                fly(g);
                true
            }
            Some(center) => blast(g, center, eaten),
        });
    }
}

fn fly(g: &mut Grenade) {
    let dim = &g.owner.dimension;
    g.age += 1;
    g.vel[1] -= 0.06;
    let next = [g.pos[0] + g.vel[0], g.pos[1] + g.vel[1], g.pos[2] + g.vel[2]];
    let cell = BlockPos::new(
        next[0].floor() as i32,
        next[1].floor() as i32,
        next[2].floor() as i32,
    );
    if let Some(old) = g.marker.take() {
        let _ = world::set_block(dim, old, "air");
    }
    let hit = world::block(dim, cell).map_or(true, |b| !b.is_air());
    if hit || g.age >= 40 {
        g.center = Some(BlockPos::new(
            g.pos[0].floor() as i32,
            g.pos[1].floor() as i32,
            g.pos[2].floor() as i32,
        ));
        g.age = 0;
        return;
    }
    g.pos = next;
    let look = match g.kind {
        Kind::Black => "black_concrete",
        Kind::White => "white_concrete",
    };
    let _ = world::set_block(dim, cell, look);
    g.marker = Some(cell);
}

/// Offsets forming a hollow sphere of radius `r`.
fn shell(r: i32) -> Vec<(i32, i32, i32)> {
    let mut out = Vec::new();
    for x in -r..=r {
        for y in -r..=r {
            for z in -r..=r {
                if f64::from(x * x + y * y + z * z).sqrt().round() as i32 == r {
                    out.push((x, y, z));
                }
            }
        }
    }
    out
}

fn movable(b: &BlockState) -> bool {
    !b.is_air() && !SAFE.iter().any(|id| b.is(id)) && !b.id().ends_with("shulker_box")
}

/// Runs one tick of a detonated grenade. Returns false when it is finished.
fn blast(g: &mut Grenade, center: BlockPos, eaten: &mut Vec<BlockState>) -> bool {
    let dim = &g.owner.dimension;
    let core = match g.kind {
        Kind::Black => "black_concrete",
        Kind::White => "sea_lantern",
    };
    // Only build the core in empty space, so it never deletes a protected block.
    if g.age == 0 && world::block(dim, center).map_or(false, |b| b.is_air()) {
        let _ = world::set_block(dim, center, core);
        g.marker = Some(center);
    }

    let step = (g.age / STEP_TICKS) as i32 + 1;
    if g.age % STEP_TICKS == 0 && step <= RADIUS {
        match g.kind {
            // Eat shells from the middle outward.
            Kind::Black => {
                for (x, y, z) in shell(step) {
                    let pos = center.offset(x, y, z);
                    if let Some(b) = world::block(dim, pos) {
                        if movable(&b) {
                            let _ = world::set_block(dim, pos, "air");
                            if eaten.len() < MAX_STORED {
                                eaten.push(b);
                            }
                        }
                    }
                }
            }
            // Fling shells outward, outermost first.
            Kind::White => {
                let r = RADIUS + 1 - step;
                for (x, y, z) in shell(r) {
                    let from = center.offset(x, y, z);
                    let s = |v: i32| v * (r + 4) / r;
                    let to = center.offset(s(x), s(y), s(z));
                    let (Some(b), Some(t)) = (world::block(dim, from), world::block(dim, to))
                    else {
                        continue;
                    };
                    if movable(&b) && t.is_air() {
                        let _ = world::set_block(dim, to, &b);
                        let _ = world::set_block(dim, from, "air");
                    }
                }
            }
        }
    }

    g.age += 1;
    if g.age < RADIUS as u32 * STEP_TICKS + HOLD_TICKS {
        return true;
    }

    if let Some(marker) = g.marker.take() {
        let _ = world::set_block(dim, marker, "air");
    }
    if g.kind == Kind::White {
        // Spray swallowed matter onto a wider sphere, every 3rd spot.
        for (x, y, z) in shell(RADIUS + 6).into_iter().step_by(3) {
            let pos = center.offset(x, y, z);
            if world::block(dim, pos).map_or(false, |b| b.is_air()) {
                let Some(b) = eaten.pop() else { break };
                let _ = world::set_block(dim, pos, &b);
            }
        }
    }
    false
}

export_server_mod!(HoleGrenades);
