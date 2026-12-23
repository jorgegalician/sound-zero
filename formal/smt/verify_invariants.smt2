; Sound Zero — Layer 4 Z3 SMT Proofs
; Each section asserts the NEGATION of an invariant and checks (check-sat).
; Every check MUST return `unsat` (meaning NO counterexample exists across ALL inputs).

(set-logic QF_BVFP)

; ---------------------------------------------------------------------------
; Proof 1: Ring slot wraparound index is strictly < capacity (32768) for ALL u64 pos
; ---------------------------------------------------------------------------
(push)
(declare-const pos (_ BitVec 64))
(define-fun cap () (_ BitVec 64) (_ bv32768 64))
(define-fun mask () (_ BitVec 64) (_ bv32767 64))
(define-fun slot () (_ BitVec 64) (bvand pos mask))
; Negation: can slot >= cap?
(assert (bvuge slot cap))
(check-sat) ; expected: unsat
(pop)

; ---------------------------------------------------------------------------
; Proof 2: Modular unread distance handles u64 wraparound without error
; For ALL read_pos : u64 and ALL delta in [64, 32768]:
;   wrapping_sub(wrapping_add(read_pos, delta), read_pos) == delta
; ---------------------------------------------------------------------------
(push)
(declare-const read_pos (_ BitVec 64))
(declare-const delta (_ BitVec 64))
(assert (bvuge delta (_ bv64 64)))
(assert (bvule delta (_ bv32768 64)))
(define-fun write_pos () (_ BitVec 64) (bvadd read_pos delta))
(define-fun diff () (_ BitVec 64) (bvsub write_pos read_pos))
(assert (not (= diff delta)))
(check-sat) ; expected: unsat
(pop)

; ---------------------------------------------------------------------------
; Proof 3: Untrusted sample-rate clamping (Invariant I3)
; For ALL raw : u32, clamp(raw) in [8000, 192000]
; ---------------------------------------------------------------------------
(push)
(declare-const raw_sr (_ BitVec 32))
(define-fun min_sr () (_ BitVec 32) (_ bv8000 32))
(define-fun max_sr () (_ BitVec 32) (_ bv192000 32))
(define-fun clamped_sr () (_ BitVec 32)
  (ite (bvult raw_sr min_sr) min_sr
    (ite (bvugt raw_sr max_sr) max_sr raw_sr)))
(assert (or (bvult clamped_sr min_sr) (bvugt clamped_sr max_sr)))
(check-sat) ; expected: unsat
(pop)

; ---------------------------------------------------------------------------
; Proof 4: Latency budget & inductive safety-offset bounds (Invariant I4)
; Models `sz_dsp::compute_safety_floor` (wired) + `SafetyOffsetTuner` (`on_clean_callback`
; tightens by 4 down to `floor`, `widen` adds any u32 deficit plus guard up to `ceiling`) for ALL buffers in
; [MIN_BUFFER_FRAMES, MAX_BUFFER_FRAMES] = [16, 4096]:
;   floor = clamp(buf + 16), initial = clamp(buf + 32), clamp(x) = min(x, 8192),
;   ceiling = clamp(buf + 32 + max(4 * buf, rate / 200)) for ALL rates in [8, 192] kHz (D38).
;   USB 32-frame scheduling reserve can raise both to at most 96 at 48 kHz.
; 4a: the safety offset always covers the IO hop (floor > buf) and
;     floor <= initial <= ceiling <= 8192.
; 4b: the full reachable set [floor, ceiling] is inductive under BOTH `tighten` (clean callback)
;     and `widen` (underrun), and steady-state [floor, initial] is closed under `tighten`.
; 4c: at buf = 64 / 48 kHz every steady-state s in [floor, initial] satisfies
;     s * 1000 <= 2 * 48000 (<= 2.0 ms), and no reachable s exceeds 352 frames (7.4 ms).
; ---------------------------------------------------------------------------
(push)
(declare-const buf (_ BitVec 64))
(declare-const s (_ BitVec 64))
(define-fun clampso ((x (_ BitVec 64))) (_ BitVec 64)
  (ite (bvugt x (_ bv8192 64)) (_ bv8192 64) x))
(declare-const reserve (_ BitVec 64))
(assert (bvule reserve (_ bv96 64)))
(assert (or (= buf (_ bv32 64)) (= reserve (_ bv0 64))))
(define-fun reserved ((x (_ BitVec 64))) (_ BitVec 64)
  (ite (bvult x reserve) reserve (clampso x)))
(define-fun floor_so () (_ BitVec 64) (reserved (bvadd buf (_ bv16 64))))
(define-fun init_so () (_ BitVec 64) (reserved (bvadd buf (_ bv32 64))))
(define-fun tighten ((x (_ BitVec 64))) (_ BitVec 64)
  (ite (bvult (bvsub x (_ bv4 64)) floor_so) floor_so
       (ite (bvult x (_ bv4 64)) floor_so (bvsub x (_ bv4 64)))))
(declare-const rate (_ BitVec 64))
(assert (and (bvuge rate (_ bv8000 64)) (bvule rate (_ bv192000 64))))
(define-fun blocks () (_ BitVec 64) (bvmul (_ bv4 64) buf))
(define-fun fivems () (_ BitVec 64) (bvudiv rate (_ bv200 64)))
(define-fun ceil_so () (_ BitVec 64)
  (reserved (bvadd buf (_ bv32 64) (ite (bvugt blocks fivems) blocks fivems))))
(declare-const widening (_ BitVec 32))
(define-fun widen ((x (_ BitVec 64))) (_ BitVec 64)
  (ite (bvugt (bvadd x ((_ zero_extend 32) widening)) ceil_so) ceil_so
       (bvadd x ((_ zero_extend 32) widening))))
(define-fun reachable ((x (_ BitVec 64))) Bool
  (and (bvuge x floor_so) (bvule x ceil_so)))
(define-fun steady ((x (_ BitVec 64))) Bool
  (and (bvuge x floor_so) (bvule x init_so)))
(assert (bvuge buf (_ bv16 64)))
(assert (bvule buf (_ bv4096 64)))
(assert (reachable s))
(assert (or
  ; 4a (only meaningful while buf + 16 fits under the 8192 clamp)
  (not (bvugt floor_so buf))
  (bvugt floor_so init_so)
  (bvugt init_so ceil_so)
  (bvugt ceil_so (_ bv8192 64))
  ; 4b: full reachable set [floor, ceiling] is closed under tighten AND widen; steady is closed under tighten
  (not (reachable (tighten s)))
  (not (reachable (widen s)))
  (and (steady s) (not (steady (tighten s))))
  ; 4c: steady-state latency at buf = 64 / 48 kHz is <= 2.0 ms
  (and (bvule buf (_ bv64 64)) (steady s)
       (bvugt (bvmul s (_ bv1000 64)) (bvmul (_ bv2 64) (_ bv48000 64))))
  (and (bvule buf (_ bv64 64)) (= rate (_ bv48000 64)) (bvugt s (_ bv352 64)))))
(check-sat) ; expected: unsat
(pop)

; ---------------------------------------------------------------------------
; Proof 5: Wait-free TripleBuffer disjoint-slot permutation invariant (Stage 2)
; For ALL valid states where {front, back, spare} is a permutation of {0, 1, 2}:
; Both producer swap (back <-> spare) AND consumer swap (front <-> spare),
; in EITHER concurrent atomic serialization order, ALWAYS preserve:
;   front, back, spare in {0, 1, 2} AND pairwise distinct (zero data races).
; ---------------------------------------------------------------------------
(push)
(declare-const f (_ BitVec 8))
(declare-const b (_ BitVec 8))
(declare-const s (_ BitVec 8))
(define-fun valid_triple ((x (_ BitVec 8)) (y (_ BitVec 8)) (z (_ BitVec 8))) Bool
  (and (bvult x (_ bv3 8)) (bvult y (_ bv3 8)) (bvult z (_ bv3 8))
       (not (= x y)) (not (= y z)) (not (= x z))))
(assert (valid_triple f b s))

; Order A: consumer swaps (f <-> s), then producer swaps (b <-> s')
(define-fun fA () (_ BitVec 8) s)
(define-fun sA1 () (_ BitVec 8) f)
(define-fun bA () (_ BitVec 8) sA1)
(define-fun sA2 () (_ BitVec 8) b)

; Order B: producer swaps (b <-> s), then consumer swaps (f <-> s')
(define-fun bB () (_ BitVec 8) s)
(define-fun sB1 () (_ BitVec 8) b)
(define-fun fB () (_ BitVec 8) sB1)
(define-fun sB2 () (_ BitVec 8) f)

; Negation: can either Order A or Order B violate valid_triple?
(assert (or (not (valid_triple fA bA sA2))
            (not (valid_triple fB bB sB2))))
(check-sat) ; expected: unsat
(pop)

; ---------------------------------------------------------------------------
; Proof 6: Volume-control clamping (Invariant I3, D11)
; `driver_clock.c`: sz_volume_from_bits / sz_volume_db_to_scalar. For ALL 32-bit patterns
; (NaN, +-inf, denormals, garbage) read from shared memory or passed by HAL clients, the
; result is a finite scalar in [0, 1].
; ---------------------------------------------------------------------------
(push)
(declare-const bits (_ BitVec 32))
(define-fun zero () Float32 ((_ to_fp 8 24) RNE 0.0))
(define-fun one () Float32 ((_ to_fp 8 24) RNE 1.0))
(define-fun min-db () Float32 ((_ to_fp 8 24) RNE (- 64.0)))
(define-fun raw () Float32 ((_ to_fp 8 24) bits))
(define-fun sanitize ((v Float32)) Float32 (ite (fp.geq v zero) (ite (fp.leq v one) v one) zero))
(define-fun x () Float32 (ite (fp.geq raw zero) one (fp.sub RNE one (fp.div RNE raw min-db))))
(define-fun db-to-scalar () Float32 (ite (fp.gt raw min-db) (fp.mul RNE x x) zero))
(define-fun in-range ((v Float32)) Bool (and (not (fp.isNaN v)) (fp.geq v zero) (fp.leq v one)))
(assert (not (and (in-range (sanitize raw)) (in-range db-to-scalar))))
(check-sat) ; expected: unsat
(pop)

; ---------------------------------------------------------------------------
; Proof 7: Per-app gain rule (Invariant I3, D14)
; `driver_clock.c`: sz_client_apply multiplies a client's samples by
;   g = (gain_generation == generation) ? sz_volume_from_bits(gain_bits) : 1.
; For ALL generations and ALL 32-bit gain patterns the app may write: g is a finite value in
; [0, 1] (so with round-to-nearest |x * g| <= |x|: a client is never amplified and no NaN/inf
; enters the mix), and a gain set for an earlier client in the slot is never applied (g = 1).
; ---------------------------------------------------------------------------
(push)
(declare-const gain-bits (_ BitVec 32))
(declare-const gain-gen (_ BitVec 32))
(declare-const gen (_ BitVec 32))
(define-fun zero () Float32 ((_ to_fp 8 24) RNE 0.0))
(define-fun one () Float32 ((_ to_fp 8 24) RNE 1.0))
(define-fun raw () Float32 ((_ to_fp 8 24) gain-bits))
(define-fun sanitized () Float32 (ite (fp.geq raw zero) (ite (fp.leq raw one) raw one) zero))
(define-fun g () Float32 (ite (= gain-gen gen) sanitized one))
(assert (not (and (not (fp.isNaN g)) (fp.geq g zero) (fp.leq g one)
                  (=> (not (= gain-gen gen)) (fp.eq g one)))))
(check-sat) ; expected: unsat
(pop)
