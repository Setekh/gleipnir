package particles

import "core:testing"

@(test)
falls_under_gravity :: proc(t: ^testing.T) {
	ps := make([dynamic]Particle, context.temp_allocator)
	append(&ps, Particle{pos = {0, 10}, vel = {2, 0}, life = 1})
	step(&ps, 0.5)
	testing.expect_value(t, ps[0].pos.x, 1)
	testing.expect(t, ps[0].pos.y < 10)
}

@(test)
burnt_out_particles_go :: proc(t: ^testing.T) {
	ps := make([dynamic]Particle, context.temp_allocator)
	append(&ps, Particle{life = 0.2}, Particle{life = 3})
	step(&ps, 0.5)
	testing.expect_value(t, len(ps), 1)
}

@(test)
a_burst_keeps_its_speed :: proc(t: ^testing.T) {
	ps := make([dynamic]Particle, context.temp_allocator)
	burst(&ps, {0, 0}, 8)
	testing.expect_value(t, len(ps), 8)
	for p in ps {
		testing.expect(t, abs(speed(p) - 4) < 0.001)
	}
}
