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
