# The physics in Engine Synthesizer

This document describes the model as the code implements it. Every equation and constant below was checked against `sim/src` (file names are given with each part). Where a model is a standard one (HLLC, Wiebe, Woschni, Flanagan's radiation load, Lighthill's jet-noise law), it was implemented from its usual textbook form; the implementation has been checked against the code, not against the original papers.

Units are SI throughout: metres, kilograms, seconds, kelvin, pascals. Crank angles in definitions are in degrees; inside the simulator they are radians.

## 1. The gas (`gas.rs`)

There is one gas: an ideal gas with R = 287 J/(kg K) and a fixed ratio of specific heats γ = 4/3, so c_v = R/(γ − 1) = 861 J/(kg K) and c_p = γ c_v = 1148 J/(kg K). Ambient is 101 325 Pa and 293.15 K.

γ = 4/3 lies between cold air (1.40) and hot burned gas (about 1.30). It was chosen because it makes every isentropic exponent a whole number or a power of two: x^(1/γ) = x^(3/4), x^((γ−1)/γ) = x^(1/4), x^(γ/(γ−1)) = x^4, x^(2/(γ−1)) = x^6 and so on. Those are computed with multiplications and square roots, which matters for speed in WebAssembly. The cost of the choice: compressed charge air comes out about 13% too cool before an intercooler, and engine torque is a few per cent lower than with γ = 1.35. Gas composition (fresh charge against burned gas) is not tracked in the pipes; the cylinders track the mass of fresh charge separately for the combustion model.

### Orifice flow

Every lumped restriction (throttles, valves, ports, wastegates, blow-off valves, intercoolers, leakage paths) uses the same compressible orifice law:

    mdot = CdA · p_up / sqrt(R T_up) · ψ(p_dn / p_up)
    ψ(x) = sqrt( 2γ/(γ−1) · (x^(2/γ) − x^((γ+1)/γ)) )

With γ = 4/3 the exponents are 1.5 and 1.75. Below the critical pressure ratio (2/(γ+1))^(γ/(γ−1)) = (6/7)^4 ≈ 0.540 the flow is choked and ψ is held at its critical value. Above a pressure ratio of 0.99 the curve is replaced by a straight line to zero, so the flow is smooth through reversal. Each step, the mass moved through an orifice between two finite volumes is limited to the estimated mass that would equalise their pressures. For a fixed upstream temperature this gives

    dm_eq = (p_1 − p_2) / (γ R T_up (1/V_1 + 1/V_2))

The requested transfer is the instantaneous flow rate times the step duration. We cap it at dm_eq. The old half-equilibrium cap imposed an extra resistance that increased with the time step. Valves, transfer ports, pockets and turbine scrolls also keep a donor reserve. This is a local estimate. Temperature changes, simultaneous flows and transport on the pipe grid still introduce time-step dependence.

### Volumes

A volume (plenum, airbox, collector, turbine inlet, crankcase, blower pocket) holds a mass m and internal energy E in a fixed volume V. Pressure is (γ − 1) E / V. Flows into and out of it carry total enthalpy c_p T of the gas they come from.

## 2. Pipes on a grid (`pipe.rs`)

A pipe is a series of straight or tapered sections. On the grid it is solved as quasi-one-dimensional compressible flow with area A(x):

    ∂(ρA)/∂t  + ∂(ρuA)/∂x            = 0
    ∂(ρuA)/∂t + ∂((ρu² + p)A)/∂x     = p dA/dx − friction
    ∂(EA)/∂t  + ∂(u(E + p)A)/∂x      = − wall heat

with E = p/(γ − 1) + ρu²/2.

- **Scheme.** Finite volume. Second-order MUSCL-Hancock: limited slopes of the primitive variables (ρ, u, p), a half-step predictor, then fluxes at each face. The limiter is the harmonic (van Leer) form, slope = 2ab/(a + b) when a and b have the same sign, else 0. The two end cells stay first order. A third-order variant (κ = 1/3 with Koren's limiter) exists but is not used: it changed spectra by under 1 dB.
- **Fluxes.** HLLC (Toro), with wave speeds estimated from the primitive-variable (PVRS) pressure p* = (p_L + p_R)/2 − (u_R − u_L)(ρ_L + ρ_R)(a_L + a_R)/8.
- **Area changes.** A face's area is the smaller of the two cells' areas, and the cell gains the source term p (A_right − A_left) in momentum.
- **Friction.** Each step, after the conservative update, the velocity is relaxed implicitly by the Darcy friction law du/dt = −(f / 2D) u|u|: u_new = u / (1 + dt (f/2D) |u|). The kinetic energy removed stays in the gas as heat.
- **Wall heat.** A heat-transfer coefficient from the Reynolds analogy, h = (f/8) ρ |u| c_p + 8 W/(m² K), drives the gas towards the wall temperature over the wetted perimeter (4/D per unit volume): T_new = T_wall + (T − T_wall) · e^(−x), with x = h (4/D) dt / (ρ c_v) and e^(−x) taken to second order.
- **Cell size.** At `final` quality the cells are 8 mm (exhaust) and 5 mm (intake) at 192 kHz; `draft` uses 16 and 10 mm at 96 kHz. The `live` levels normally size the cells from each pipe’s peak wave speed and a target CFL number of 0.88. Light budgets about ten cells per 1 kHz wavelength in ambient air for its long outlets (nominal spacing 35.5 mm). Heavy uses 11.8 mm there. The actual spacing divides the pipe length evenly. Each sample at the internal rate is normally one step; more steps are taken only if a pipe's CFL limit requires it.

### Pipe ends

- **Closed:** a mirror state.
- **Into a volume** (`reservoir_face`): if gas leaves the pipe, the face pressure is the volume's pressure, the outgoing Riemann invariant u + 2a/(γ − 1) is carried to the face, and the flow chokes at the face if it would be supersonic. If gas enters the pipe, it enters isentropically from the volume at rest, matched to the pipe's outgoing wave. The two branches meet smoothly at zero flow.
- **Open to the air:** the same boundary against atmospheric pressure plus a radiation pressure. The radiation load is Flanagan's parallel resistance and inductance for a piston in a baffle:

      R = 128 ρ c / (9 π² A),   L = 8 ρ / (3 π sqrt(π A))
      p_rad = R (Q − U_L),       dU_L/dt = p_rad / L

  where Q is the volume flow out of the end. p_rad and the face flow Q(p_rad) are solved together each step by a secant search (with a bracketed fallback).

## 3. Pipes along characteristics (`wave.rs`)

The `+W` quality levels use characteristics for the snorkel, charge pipes and eligible intake runners. In a uniform pipe of gas at one entropy the two Riemann variables

    λ = A + kU   (travels right at u + a)
    β = A − kU   (travels left at a − u)

with A = a/a_ref = (p/p_atm)^((γ−1)/(2γ)) = (p/p_atm)^(1/8), U = u/a_ref and k = (γ − 1)/2 = 1/6, are carried unchanged along their characteristics. Each direction of a pipe is then a delay line, and each sample's delay follows from its own speed. Faster, higher-pressure samples catch slower ones, which is how a wave steepens; where samples would overtake, their arrival times are pooled, which turns the front into a shock one sample thick and dissipates it. Area changes are steps at constant pressure; friction and wall heat are lumped per pipe.

Losses and filtering in a characteristic pipe:

- **Band-limited reading** (`BAND_LIMIT = 2`). Each delay line reads the mean of what arrives over a sample period, averaged over two periods (a triangle kernel, as in polyBLEP). A step's position between two samples survives as the split of a two-sample ramp, so fronts do not alias.
- **Boundary-layer loss** (`KIRCHHOFF`). Kirchhoff's wide-tube loss for viscous and thermal boundary layers, with the same amount of phase lag:

      α = sqrt(ω ν / 2) / (r c) · (1 + (γ − 1)/sqrt(Pr))   nepers per metre

  for each pipe's radius r and gas temperature (ν from Sutherland's law for air at atmospheric pressure, Pr = 0.71). In the time domain this is exp(−a sqrt(s)) per crossing, with a = len · (1 + (γ − 1)/sqrt(Pr)) · sqrt(ν) / (r c). The sqrt(s) is approximated by seven first-order high-pass sections with poles at 20 Hz × 4^k; magnitude and phase are within 10% and 10 degrees of the exact form from 100 Hz to 20 kHz. The per-metre form was derived for this project from the wavenumber quoted in [arXiv 1812.11063](https://arxiv.org/pdf/1812.11063); see also [Weston 1953](https://www.ece.uvic.ca/~bctill/papers/numacoust/Weston_1953.pdf) for the wide-tube regime. Bulk (classical) absorption is under 2% of this at 10 kHz over these lengths and is left out.
  On the grid, gas exchanges momentum with three passive wall velocities in each cell. Logarithmic quadrature at 40, 400 and 4000 Hz approximates the same square-root response. The finite band correction is 1/0.91. The gas and wall velocities exchange equal impulses. Dissipated kinetic energy remains in the gas as heat. Grid weights use the starting temperature and density, while the characteristic path tracks the mean temperature. Only the active solver applies wall loss. Packing and steady wall friction are separate effects. This targets the decay of resolved low modes. Numerical diffusion still affects the high end.
- **Treble loss, fitted, not physical** (`TREBLE_HZ = 5000`). At high load, exhaust pulses steepen into true shocks in the model, and the open end radiates each one as a click. The grid solver does not produce them only because it damps waves shorter than about eight cells, which is a numerical effect. To match it, each crossing also passes a second-order Butterworth low-pass with cutoff 5 kHz × (1 m / length)^(1/4), read ahead by its own low-frequency delay so pipe lengths and tuning are unchanged. 5 kHz was fitted to the grid's spectra above 4 kHz. This term copies a numerical artifact and is labelled as fitted in the app.
- **Mufflers.** The grid resolves changes of cross-section, friction and absorption in the chamber. The older characteristic outlet approximates the restriction with a fitted loss on the tailpipe dynamic head (`MUFFLER_ZETA = 7`, adjustable with `muffler_zeta`). That surrogate applies only to the diagnostic characteristic outlet. Adding it again to the resolved grid would count the restriction twice.

### Flow reversal on overrun

With the throttle closed and the crank still turning, a cylinder can pull gas back from the exhaust. A negative pressure pulse at the open tip can draw in cooler ambient air while hot gas enters the other end. A single entropy value for the whole pipe cannot track these two fronts. The legacy travel-time model can report a sustained imbalance between its boundary fluxes and the gas represented in the pipe. It can also change the effective acoustic length too quickly and exaggerate the sound on lift.

The default exhaust path keeps primary pipes, secondary branches up to any merge or turbine, and the full outlet on the finite-volume grid. With outward-positive mass fluxes at both ends, the storage change is −Δt (ṁ_left + ṁ_right). Internal face fluxes cancel, including at area changes. Local mass, momentum and energy give each cell its own temperature and sound speed. The same radiation load and microphone still operate on the tip flow. There is no throttle-triggered gain or solver switch.

For native diagnostic comparisons only, `ENGSIM_WAVE_KINDS=snorkel,secondary,outlet` restores the older routing in a `+W` run. `ENGSIM_WAVE_KINDS=snorkel,secondary` isolates the outlet change. Unset this variable for normal use and regression tests.

The remaining characteristic pipes still approximate mass storage. Engines with individual throttles also keep grid runners for idle stability.

### Muffler packing (`acoustics.rs`, `pipe.rs`, `wave.rs`)

The library uses a wall friction coefficient of at least 0.1 to mark a packed section. The lining loss scales with the exposed wall area per volume, which is proportional to 1/D for a circular bore. The high-frequency amplitude loss in nepers per metre is

    a = −ln(1 − A) · (0.17 / 0.50) / D

Here D is in metres. A = 0.20 and the 600 Hz corner are the existing fitted values, referenced to the default 0.50 m chamber with a 0.17 m bore. A longer chamber or smaller bore increases the attenuation. Plain pipes do not get this extra loss. The native experiment settings `ENGSIM_ABSORB` and `ENGSIM_ABSORB_HZ` set the reference fraction and corner for both paths. Zero disables packing while leaving friction in place.

In the characteristic solver, each crossing retains exp(−a L) of the high-frequency component over length L. The low-frequency part passes through the existing first-order shelf. In the grid solver, a local auxiliary velocity v follows the gas velocity u. With ω = 2π times the corner frequency, the equivalent moving mass per unit volume is M = 2 ρ₀ c₀ a / ω, evaluated at the pipe's initial state. The lining step integrates

    dv/dt = ω (u − v)
    ρ du/dt = −M ω (u − v)

At steady flow the slip goes to zero. For small, high-frequency travelling waves, the kinetic part carries half the acoustic energy, so a momentum relaxation rate of 2 c₀ a gives the target amplitude decay in the weak-loss limit. Backward Euler damps slip monotonically. Equal and opposite impulses conserve the momentum of gas plus auxiliary mass during this step. The energy transferred from the gas is the change in ½ M v². Lost relative kinetic energy becomes heat. This reduced model approximates a lined duct. It does not resolve porous material, baffles or perforations. The solvers share limiting loss and corner settings, but differ in dispersion and intermediate-frequency response.

## 4. Cylinders (`engine.rs`)

Each cylinder (or rotor face) is a single zone of gas with mass m, internal energy E and volume V(θ). It also tracks how much of its mass is fresh charge.

- **Kinematics.** Slider-crank: the piston's distance below top dead centre is x(θ) = r + l − (r cos θ + sqrt(l² − r² sin² θ)), with crank radius r = stroke/2 and rod length l. V = V_c + A_p x, with the clearance volume from the compression ratio.
- **Piston work.** Over each step the gas is compressed or expanded isentropically: E ← E · (V_0/V_1)^(γ−1), a cube root for γ = 4/3. The work E_0 − E_1 − p_atm (V_1 − V_0) goes to the crank (the piston's underside sees atmospheric pressure in a four-stroke and crankcase pressure in a two-stroke).
- **Valves.** A poppet valve is an orifice with discharge coefficient 0.62 on the curtain area n π d L(θ), capped at 0.9 of the valve's own area. The lift curve is L(θ) = L_max · sin(π x)^1.4, with x running from 0 to 1 across the seat-to-seat window. On the pipe side the valve exchanges gas with 35 mm of port, limited to half the pipe. A partially covered edge cell contributes only its covered fraction. Outflow follows the participating mass and inflow follows the participating volume. The exhaust orifice flow also carries the stochastic variation described below.

**Exhaust turbulence.** Each piston cylinder or rotary chamber has a separate seeded process. The same calculation runs at the exhaust ports of a two-stroke. For either direction of flow, the upstream ideal-gas density and the magnitude of the unperturbed orifice mass flow give a representative velocity U. The effective area S already includes the discharge coefficient.

    U = |ṁ| / (ρ_up S)            D_eff = sqrt(4 S / π)
    f_c = min(0.24 U / D_eff, 8000 Hz)
    I = 0.045 U / (U + 0.05 c_up)

The convective time scale sets the filter bandwidth. The fractional intensity tends to zero as the pressures equalize. The 0.24, 0.045 and 0.05 coefficients are modeling choices, and the 8 kHz cap bounds the bandwidth for small openings across quality levels. They have not been calibrated to recordings. This treats all exhaust valves of a cylinder as one effective opening.

For substep Δt, h = π f_c Δt and r = (1 − h)/(1 + h). The filter updates x to r x + sqrt(1 − r²) ξ using an independent unit-variance input ξ. This keeps the stationary variance independent of the step size at fixed flow. Closing the port clears the filter state. The solver multiplies the orifice flow by 1 + clamp(I x, −0.25, 0.25) before applying the existing transfer limits, so one transfer determines mass and enthalpy on both sides. Intake flow and the separate tailpipe noise model are unchanged. A seed still gives repeatable runs, though earlier builds drew the shared turbulence from the combustion generator and therefore produced different sequences.

**Regression measurement.** At 4,800 rpm a four-stroke cycle takes exactly 1,200 output frames. The LS9 test averages ten complete cycles of each exhaust channel, subtracts that average cycle, and bounds residual power relative to the repeating component. The residual includes combustion variation. Its lower bound guards against simply silencing the texture. The test uses final, light and heavy solver settings.
- **Cam timing.** Events published at a checking lift h are converted to seat-to-seat events through the lift curve: the curve crosses h at x_h = asin((h/L_max)^(1/1.4)) / π from each end, so the seat-to-seat duration is the quoted duration divided by (1 − 2 x_h). A second cam profile (VTEC-style switching) changes per cylinder at its next firing top dead centre, where both valves are shut.

### Combustion

The burn is planned at intake closing from the trapped fresh charge m_fresh and the residual-gas fraction x_res = 1 − m_fresh/m:

    load      = min(m_fresh / (ρ_atm V_d), 1.2)
    duration  = (40 + 14 N/6000 + 20 (1 − load) + 60 max(0, x_res − 0.12)) degrees
                × (1 + σ g),  clamped to 0.6..1.8 of that,  σ = 0.035 + 0.5 max(0, x_res − 0.18)
    advance   = 0.517 · duration − 8 degrees, clamped to 2..60
    heat      = heat_q · m_fresh · efficiency

N is engine speed in rpm and g is unit-variance random noise, so cycles vary. Each chamber draws burn variation from its own deterministic stream. Each microphone draws jet noise separately. Removing an output cannot change the burn. Seeds reproduce a run within this model version, though the sequence differs from older builds. heat_q is the heat released per kilogram of trapped air (default 2.5 MJ/kg; fuel's heating value over a stoichiometric air-fuel ratio, about 3 MJ/kg, less incomplete combustion). The efficiency also carries cycle-to-cycle variation, and very dilute charges (x_res above 0.32) burn partly or not at all. Definitions may scale the duration (`burn_scale`).

The heat is released along a Wiebe curve, x_b = 1 − exp(−5 (θ/Δθ)³) (efficiency parameter 5, form factor 2), ended at 1.15 of the duration.

Boosted engines may add a knock-limited spark retard: the advance falls by `knock_retard` degrees per bar of cylinder pressure at intake closing above `knock_onset_bar`, never below 1 degree.

**Mixture and fueling.** The equivalence ratio φ changes the burn: lean, heat scales with φ; rich, air limits it (a few per cent more heat up to φ 1.1, then less) and the excess fuel leaves unburned. Burn duration lengthens away from φ 1.05 (laminar flame speed taken as 1 − 2.1 (φ − 1.05)², floored at 0.3, with burn time proportional to it to the power −0.7). Very lean or very rich cycles misfire. All of these curves are estimates. At the default φ = 1 the code takes the original path and draws no random numbers.

### Wall heat: Woschni

    h = 3.26 · B^(−0.2) · (p/1 kPa)^0.8 · T^(−0.55) · w^0.8      W/(m² K)
    w = 6.18 S_p                                                   during gas exchange
    w = 2.28 S_p + 3.24e−3 · V_d T_ivc / (p_ivc V_ivc) · (p − p_mot)   otherwise

S_p is the mean piston speed (2 × stroke × revolutions per second), p_mot the motored pressure (isentropic from intake closing), B the bore. The wetted area is both end faces plus the exposed liner, the wall is at 450 K, and the heat is removed from the cylinder's energy each step. These are Woschni's standard constants.

### Engine kinds

- **Four-stroke piston engines**, any number of cylinders and banks. Firing angles are given per cylinder (0 to 720 degrees). Banks are given as cylinder-axis directions, so V, flat, W, VR and radial layouts are all the same model with different geometry.
- **Two-strokes** (`kind: "two_stroke"`). A 360-degree cycle. Each cylinder has its own crankcase gas, filled through reeds (open with the pressure difference, no reverse flow), a piston port, or a rotary disc, and compressed by the descending piston. The piston crown uncovers the exhaust and transfer ports, with open area following piston travel. The share of fresh charge in what leaves the exhaust port is taken as the square of its share in the cylinder (between perfect displacement and perfect mixing, an estimate); 80% of spilled fresh charge returns if the pipe's reflected wave pushes gas back before the port closes. Each cylinder can have a tapered expansion chamber (header, diffuser, belly, baffle cone, stinger) on the grid solver.
- **Wankel rotaries** (`kind: "wankel"`). Each rotor face is a chamber with a 1080-degree cycle, three per rotor, 360 shaft degrees apart. Volume is sinusoidal in shaft angle, V = V_c + (V_d/2)(1 − cos(4π θ/1080°)), with displacement per chamber 3·sqrt(3)·e·R·w. Ports replace valves: a flow area that ramps open and shut as the rotor uncovers it. Wall heat uses the chamber's own wetted area and the flank's surface speed. Burn duration is scaled to the longer cycle, so a burn takes the same share of the cycle as in a piston engine; the rotary definitions also set `burn_scale` to 1.25 (an estimate) for the long, thin chamber. Apex-seal leakage is not modelled.

Two-stroke inlet runners stay on the grid even with a shared throttle. The crankcase exchanges mass directly with the runner cells. In an expansion chamber, nominal grid spacing is limited to half the 35 mm port length so the returning pulse loses less detail on coarse grids.

## 5. Intake and exhaust plumbing (`engine.rs`, `spec.rs`)

A definition gives geometry; `EngineSpec::finish` builds the system and fills anything left out by rules of thumb from bore, stroke and cylinder count.

- **Intake:** snorkel pipe (open end, radiates), airbox volume, throttle orifice (opening follows the command to the power 1.6), plenum volume, one runner pipe per cylinder. Engines with individual throttles (`itb`) have a throttle per runner, and each open throttle radiates.
- **Exhaust:** one primary pipe per cylinder into a collector volume per exhaust group; then either secondary pipes into a merge volume feeding one or more outlets, or an outlet per group. An outlet is a mid pipe, a muffler section and a tailpipe whose open end radiates. Groups may mix banks, which is how 180-degree headers and twin-scroll turbines are expressed.

## 6. Sound (`engine.rs`, `audio.rs`, `live.rs`)

Each opening to the air (every tailpipe, the intake snorkel, each open individual throttle, a blow-off vent) is a monopole source. The pressure at the microphone, 1 m away, is

    p = ρ_0 · dQ/dt / (4 π r)

where Q is the volume flow out of the opening. This is summed into an exhaust pair (panned left and right by position) and an intake channel.

Added terms that are not resolved by the 1D model:

- **Jet noise** at each tailpipe (and a blow-off vent): Lighthill's eighth-power law, acoustic power W = 3e−5 · ρ u⁸ A / c⁵, radiated as p_rms = sqrt(W ρ c / (4π r²)) of band-pass noise centred on a Strouhal number of 0.25 (f = 0.25 u/D, held between 150 Hz and 6 kHz).
- **Structure noise.** Pressure rise drives five estimated block modes at 280, 760, 1680, 3100 and 5100 Hz. Combustion adds short noise bursts. Valve closing excites two impact filters. A continuous noise source follows speed and cylinder count. The valve and continuous sources have independent pressure gains applied after synthesis. An air-cooled fan contributes on selected engines. See the [F20C comparison](listening.md#honda-f20c-engine-bay).
- **Turbo whistle**, a stand-in (section 8).

The simulation rate (48 to 192 kHz) is brought to 48 kHz by a windowed-sinc decimator (Blackman window, 48k + 1 taps for a ratio k, cutoff 0.45/k). Live playback filters each of the four sources separately. The [listener](../sim/src/listener.rs) mixes them using fixed relative delays, gains and first-order filters. Rear and engine bay add an early reflection 56 samples after the direct arrival. All paths run continuously, and switching smooths the weights with a 10 ms time constant. The shared acoustic stage adds diffuse reflections and EQ.

The live gain reference R is the stock engine's simulated stereo RMS at full throttle and 65% redline. For the linked detector level divided by R, x, the gain before the asymmetric soft limiter is (0.14/R) × clamp(x, 0.04, 3)^(−0.22) × min(1, 3/x)^0.75. Both playback paths use a stereo-linked power detector with a 10 ms attack and a 250 ms release.

The offline renderer primes the filters and detector from up to 250 ms of the scene's warmup. It writes the stems as 32-bit float pascals. For the listening mix it applies optional level compression, soft clipping and an 8 ms smoothstep taper at each boundary, shortened for very short clips. One gain adjustment for both channels caps the sample peak at 0.84 and the estimated reconstruction peak at 0.87. The estimate checks the three quarter-sample positions with a 32-tap Blackman-windowed sinc. Other reconstruction filters can give slightly different peaks.

For individual throttles, a step in the commanded opening can create an impulse in the intake sound through the flow derivative. Live commands pass through two cascaded first-order filters with 1.5 ms time constants. Drive eases the throttle down and back up over the first and last 8 ms of a shift, retaining the ignition or fuel cut. A live engine change lets the outgoing engine play through a 5 ms fade before the new session starts its own fade-in.

## 7. Crank, controls and drive (`engine.rs`)

- **Crank:** J dω/dt = T_gas − T_friction − T_drive − T_load. Friction is a mean effective pressure, FMEP = friction_scale × (0.70 + 0.11 N + 0.03 N²) bar with N in thousands of rpm, applied as torque FMEP · V_d / (4π). T_drive is a supercharger's drive torque; T_load is the dyno, the car, or nothing.
- **Controls** imitate an ECU: an idle air loop that integrates on the logarithm of the opening plus a fast spark-efficiency reserve, a rev limiter (fuel cut or spark cut) and an overrun fuel cut. These are control stand-ins, not physics.
- **Modes:** free (no load), dyno (speed held), and Drive (section 9).

### Afterfire and fueling

Unburned fuel and spare air leave each cylinder with its exhaust gas into a per-group reservoir that stands for the collector and the pipe just after it. A reservoir ignites when it holds enough flammable mixture and there is a flame (from a cylinder that has just burned, or a late burn with the valve open) or the collector wall is above 1050 K; the heat goes into the collector volume over a 1.5 ms Wiebe curve, and the pressure rise travels and radiates through the same model as everything else. Every threshold, efficiency and time constant here is an estimate chosen to give plausible behaviour.

### Lift-off pops

A separate control models fuel on the port walls. A share of the injected fuel lands on a film that evaporates with a time constant of 0.35 s; while the injectors work the cylinder still gets its commanded mixture, so the film only records how hard the engine has been working. When the injectors shut (overrun, gear change, fuel-cut limiter) the film keeps evaporating into the small charge of a shut throttle. A few such cycles light late and carry a flame into the exhaust; the rest pass their fuel and air on to gather in the exhaust, where a flame lights the gathered charge all at once. So a few large pops follow a lift and then die away as the film is used up. These numbers are estimates too.

## 8. Forced induction (`boost.rs`, `turbo.rs`)

Boost devices are lumped elements that move gas between the simulator's volumes, like the throttle does. They are allowed only on engines with one throttle and a plenum.

### Superchargers

Positive-displacement blowers, Roots and twin-screw.

A blower is a set of rotor pockets, each with its own gas. The rotors turn at a fixed ratio to the crank. Over one rotor revolution a pocket:

1. fills from the inlet volume while its volume grows from a small carry-back volume to the full pocket;
2. is carried round sealed (a twin-screw pocket is squeezed to its built-in volume ratio; a Roots pocket keeps its volume);
3. opens to the outlet over the helix twist while still at inlet pressure, so outlet gas rushes back into it;
4. is squeezed into the outlet as the lobes mesh, down to the carry-back volume, whose gas then expands back into the inlet.

Pocket spacing follows the lobe pitch. The fill and discharge strokes each occupy at most 144 degrees. With two lobes this leaves 36 degrees between intake closure and discharge for the outlet to open and, in a screw machine, for compression. This is a geometric approximation.

A Roots blower with two rotors of n lobes has 2n pockets per revolution, alternating between the rotors. The whine is the pulses of that backflow and refill, at pockets × rotor speed, with a size set by the pressure ratio; nothing is a programmed tone. The drive torque is the work the pockets' volume changes do on their gas, divided by a mechanical efficiency, plus shaft drag; so the Roots blower's isochoric (Δp·V) loss appears without being put in. Clearance leakage is one orifice from outlet to inlet. A bypass valve opens from outlet to inlet as manifold vacuum rises, through a lagged diaphragm. An intercooler is an orifice with a pressure loss that removes a share (its effectiveness) of the charge temperature above the coolant's. The pocket ports' discharge coefficient is 0.8.

### Turbochargers

- **Compressor.** One speed line in non-dimensional form: isentropic head coefficient ψ against flow coefficient φ = ṁ / (ρ_in u_2 D_2²). Left of the surge line, and through reverse flow, it is the Moore-Greitzer cubic, ψ = ψ_0 + H (1 + 1.5 x − 0.5 x³) with x = φ/W − 1, which rises from the shut-off head to its peak at the surge line φ = 2W. Right of it a parabola falls from that peak to zero head at choke. Pressure ratio is (1 + ψ u_2² / (c_p T_in))^4 (the exponent γ/(γ − 1) = 4), so speed lines scale with tip speed as Casey and Robinson's relations do. Below the design tip speed the line's flow coefficients shrink by 0.55 + 0.45 u_2/u_2,design (an estimate), so the surge line leans the way real maps do. Efficiency peaks at the design flow and falls as 1 − 0.8 ((φ − φ_d)/φ_d)². Past choke the wheel adds no head and the passage costs about one dynamic head of the excess flow.
- **Compressor duct.** The flow through the compressor is a state (Greitzer's compression-system model): dṁ/dt = (A/L)(p_in · PR(ṁ) − p_out), updated semi-implicitly. Surge oscillation can therefore emerge when the throttle shuts with no blow-off valve.
- **Turbine.** A quasi-steady nozzle per scroll (the orifice law above) from the turbine inlet volume to the turbine outlet volume. The gas gives up η Δh_s, with Δh_s = c_p T_in (1 − (p_out/p_in)^(1/4)) and η = η_peak (1 − ((BSR − 0.7)/w)²) in blade speed ratio BSR = u_t / sqrt(2 Δh_s), never below zero. No reverse flow through the wheel.
- **Shaft.** One inertia whose kinetic energy takes turbine work and gives up compressor work and a bearing loss proportional to speed squared. Turbo lag is not scripted; it emerges.
- **Wastegate:** an orifice from turbine inlet to outlet, opened by a lagged spring-and-diaphragm actuator fed with compressor-outlet pressure. Optional electronic boost control bleeds the actuator signal with a duty cycle (feed-forward plus a PI loop on manifold boost).
- **Blow-off valve:** an orifice from the throttle inlet, opened by charge pressure above manifold pressure, either to a short vent pipe open to the air (which radiates, including its jet noise) or back to the compressor inlet.
- **Plumbing:** airbox, compressor, compressor outlet volume, charge pipe, intercooler, second charge pipe, throttle, plenum. Charge pipes are wave pipes like the rest. On the exhaust side each group's collector becomes a turbine scroll (twin-scroll is two groups into one turbine). Parallel twin turbos split the exhaust groups between them, each with its own intake and exhaust path.
- **Compressor sound, an acoustic approximation.** The intake channel combines shaft-synchronous blade-pass tones with filtered turbulent noise. An estimated housing response rolls off the tones above 6.5 kHz and tapers them over the last 2 kHz of the passband. Forward flow sets the loading envelope. Reverse flow and the pressure difference across the compressor drive broadband bursts during surge. The solver determines their timing. The whistle gain controls this entire source. Vent radiation has a separate estimated 8 dB engine-bay shielding loss. These levels and the 205's effective relief diameter are listening estimates without vehicle-specific calibration.

When a definition leaves turbo sizes out, `finish_turbo` in `spec.rs` derives them (all estimates): the compressor is sized so the engine's air flow at a match speed (default 0.6 of the redline) sits at a design flow coefficient of 0.11 and peak head coefficient 0.58; the turbine area gives 1.3 times the compressor's power there from 1050 K exhaust; inertia is 2.7e−5 kg m² scaled with wheel diameter to the fifth power from a 52 mm reference.

## 9. Vehicles in Drive (`engine.rs`, `Drive::for_engine`)

In Drive the engine pushes a vehicle through a clutch and a gearbox.

- **The vehicle.** A definition may carry a `vehicle` block for the car or motorcycle the engine came in: curb mass, gear count and ratios, final drive, rolling radius, tyre size, which wheels are driven, drag area. Missing values are derived (geometric gear series by vehicle kind, a final drive from the top speed or from the speed where published power meets rolling resistance and drag, typical radius and drag area). Without a block the engine pushes a generic car scaled to its displacement.
- **Road load:** rolling resistance 0.012 × weight plus aerodynamic drag ½ ρ CdA v² with ρ = 1.2 kg/m³. 85% of engine torque reaches the wheels in cars, 90% in chain-drive motorcycles.
- **Clutch.** A simulated driver feeds in the clutch as revs rise above idle. The clutch locks when the driven shaft catches the crank, allowing for tyre slip. The driver model below applies to presets with a vehicle definition. The generic car retains its simpler coupling.
- **Tyres:** the driven wheels turn with the engine, and the tyre force rises with slip to a peak at 9% and falls to three-quarters of the peak by 49%. Peak grip is μ times the load on the driven wheels, with μ set by tyre era (0.85 for bias-ply tyres and anything before 1975, 1.15 for ZR-rated tyres from 2000, 1.0 otherwise) and load transfer from a centre of gravity at 0.2 of the wheelbase. A motorcycle's force is capped at 1 g as a stand-in for the wheelie limit.
- **Traction control** trims engine output to stay near peak grip. During launch it compares the force implied by average crank torque with available grip. It trims twice as fast as it restores output to limit wheelspin at lock. After lock the controller uses tyre slip.
- **Gearbox:** automatic upshifts at 0.96 of the redline with a 0.18 s throttle cut, downshifts when revs fall low.

For take-off, let Δ be 28% of the angular speed range from idle to redline and k the overall ratio divided by tyre radius. The driver requests a torque of Tref × max(ω − ωidle, 0)/Δ × (1 + max(ω − kv, 0)/Δ). The second factor adds damping while the crank outruns the wheels. Tref is published peak torque or an estimate of 105 N·m per litre. Capacity rises from zero at closed throttle to 130/105 × Tref at one-third pedal. These are control estimates. There is no timer or target launch rpm.

The model estimates driven shaft speed from road speed using the rising part of the tyre force curve. If the tyres transmit a fraction f of peak grip, the shaft turns at kv/(1 − 0.09f). Once it catches the crank above 102% of idle, the locked equations take over without resetting crank or road speed. This approximates wheel dynamics during launch and omits separate wheel inertia.

During the last 45% of a locked shift the clutch removes slip with a smoothstep envelope. Let k be the new overall ratio divided by tyre radius, J the crank inertia and M the vehicle mass. The full synchronizing impulse is (ω − kv)/(1/J + k²/M). Each partial impulse I reduces crank speed by I/J, changes road speed by kI/M and dissipates I(ω − kv) − ½I²(1/J + k²/M) as heat. The speeds in this expression are evaluated before the impulse. Stats.sync_heat tracks this synchronization loss, including launch lockup. It excludes ordinary slipping during launch. This reduced model assumes traction during synchronization and has no separate clutch temperature state.

Not modelled: wheelies, gearbox and wheel inertia, downforce, torque converters.

## 10. Checks built into the CLI

- `engsim selftest`: a closed-open tube rings at the frequency theory gives (with end correction), and a sealed shock tube conserves mass to rounding.
- `engsim libtest`: definition parsing, derived defaults, crank-pin sharing, cam conversion and the other library rules.
- `engsim validate`: each real engine at its published peak-torque and peak-power speeds; `--write` regenerates `engines/VALIDATION.md`.
- `engsim boost ...` and `engsim turbo ...`: rig tests of the blower and the turbocharger elements (delivered volume, work against Δp·V, map reproduction, turbine curve, energy and mass balances, transmission loss, spool, surge on lift-off).
- `engsim afterfire ...` and `engsim liftoff ...`: the fueling models across every engine.

### Short throttle transients and chamber outlets

In live playback, naturally aspirated engines with a shared throttle have an additional
stereo-linked peak control after the normal level adjustment and before soft limiting.
It measures absolute throttle movement with a 35 ms decay and follows combined channel
power with 0.55 ms attack and 16 ms release. The correction fades in between 5% and 27%
accumulated travel and reduces only the excess above an indicated 0.20 RMS. This lets a
short intake pressure front and a later exhaust front pass through the same control.
It does not change throttle motion, fuel cut, the slow level detector or the raw stems.

An expansion chamber ending directly in an open stinger uses a first-order 3.6 kHz
low-pass on the volume flow sent to the microphone before differentiation. This is
an estimated acoustic roll-off for those sharp pulses. Pressure waves in the chamber,
reflections and port flow remain unchanged. Engines with conventional tailpipes retain
their existing radiation response. See the [library listening check](listening.md#whole-library-listening-check).
