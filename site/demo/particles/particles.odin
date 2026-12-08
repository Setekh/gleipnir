package particles

import "core:math/linalg"

Vec2 :: [2]f32

Particle :: struct {
	pos:  Vec2,
	vel:  Vec2,
	life: f32,
}

GRAVITY :: Vec2{0, -9.8}

// Advances every particle by dt seconds, and drops the ones that burnt out.
step :: proc(ps: ^[dynamic]Particle, dt: f32) {
	for i := len(ps) - 1; i >= 0; i -= 1 {
		p := &ps[i]
		p.vel += GRAVITY * dt
		p.pos += p.vel * dt
		p.life -= dt
		if p.life <= 0 {
			unordered_remove(ps, i)
		}
	}
}

speed :: proc(p: Particle) -> f32 {
	return linalg.length(p.vel)
}

// A burst of n particles fanning out from origin.
burst :: proc(ps: ^[dynamic]Particle, origin: Vec2, n: int) {
	for i in 0 ..< n {
		angle := f32(i) / f32(n) * linalg.TAU
		append(ps, Particle{pos = origin, vel = {linalg.cos(angle), linalg.sin(angle)} * 4, life = 2})
	}
}
