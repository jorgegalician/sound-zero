; Sound Zero — Layer 4 Z3 SMT Proofs
; Each section asserts the NEGATION of an invariant and checks (check-sat).
; Every check MUST return `unsat` (meaning NO counterexample exists across ALL inputs).

(set-logic QF_BV)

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
; Proof 4: Latency budget (Invariant I4)
; At 48 kHz and 64-frame buffer, for ALL safety offsets in [0, 32],
; added frames * 1000 <= 2 * 48000 (i.e. <= 2.0 ms)
; ---------------------------------------------------------------------------
(push)
(declare-const safety_offset (_ BitVec 64))
(assert (bvule safety_offset (_ bv32 64)))
(define-fun total_frames () (_ BitVec 64) (bvadd (_ bv64 64) safety_offset))
(define-fun lhs () (_ BitVec 64) (bvmul total_frames (_ bv1000 64)))
(define-fun rhs () (_ BitVec 64) (bvmul (_ bv2 64) (_ bv48000 64)))
(assert (bvugt lhs rhs))
(check-sat) ; expected: unsat
(pop)
