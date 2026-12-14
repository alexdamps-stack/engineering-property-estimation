import Std

namespace Flowsheet

-- A network is a conjunction of relations over shared stream variables.
-- The same stream ID denotes the same state at both connected ports.
def Network {UnitId StreamId State : Type}
    (equations : UnitId → (StreamId → State) → Prop)
    (streams : StreamId → State) : Prop :=
  ∀ unit, equations unit streams

inductive Species where
  | methanol | hydrogen | co | methane

abbrev Rates (K : Type) := Species → K

structure Plant (K : Type) where
  pressure : K
  extent : K
  recycle : Rates K
  charge : Rates K
  effluent : Rates K
  hpVapor : Rates K
  crude : Rates K
  purge : Rates K
  product : Rates K
  lightEnds : Rates K

section Synthesis
variable {K : Type} [Lean.Grind.Field K] [LE K]

def feed : Rates K
  | .methanol => 0
  | .hydrogen => 126/5
  | .co => 64/5
  | .methane => 2

def generation (ξ : K) : Rates K
  | .methanol => ξ
  | .hydrogen => -(2 * ξ)
  | .co => -ξ
  | .methane => 0

-- flash T p inlet vapor liquid supplies the equilibrium selection rule.
-- Component conservation is also enforced explicitly by the plant.
abbrev Flash (S : Type) := S → S → Rates S → Rates S → Rates S → Prop

structure Synthesis (flash : Flash K) (s : Plant K) : Prop where
  pressure : s.pressure = 50
  mixer : ∀ i, s.charge i = feed i + s.recycle i
  conversion : s.extent = s.charge .co / 4
  reactor : ∀ i, s.effluent i = s.charge i + generation s.extent i
  knockout : ∀ i, s.hpVapor i + s.crude i = s.effluent i
  highEquilibrium : flash 305 s.pressure s.effluent s.hpVapor s.crude
  divider : ∀ i, s.recycle i = 3/10 * s.hpVapor i
  purge : ∀ i, s.purge i = s.hpVapor i - s.recycle i
  degasser : ∀ i, s.product i + s.lightEnds i = s.crude i
  lowEquilibrium : flash 310 20 s.crude s.lightEnds s.product
  physical : ∀ i, 0 ≤ s.hpVapor i ∧ 0 ≤ s.crude i ∧
    0 ≤ s.product i ∧ 0 ≤ s.lightEnds i

-- Internal recycle cancels for every equilibrium law satisfying the balances.
theorem plant_balance {flash : Flash K} {s : Plant K}
    (h : Synthesis flash s) (i : Species) :
    s.product i + s.lightEnds i + s.purge i = feed i + generation s.extent i := by
  rw [h.degasser i, h.purge i]
  have balance := h.knockout i
  rw [h.reactor i, h.mixer i] at balance
  grind

end Synthesis

-- Exact correction for dissolved CO, regardless of how the split was obtained.
theorem extent_from_crude_CO {flash : Flash Rat} {s : Plant Rat}
    (h : Synthesis flash s) :
    31 * s.extent + 3 * s.crude .co = 128 := by
  have balance := h.knockout .co
  have conversion := h.conversion
  rw [h.reactor, h.mixer, h.divider] at balance
  rw [h.mixer, h.divider] at conversion
  simp only [feed, generation] at balance conversion
  grind

-- Nonnegative dissolved CO bounds conversion even before solving the flash.
theorem extent_upper_bound {flash : Flash Rat} {s : Plant Rat}
    (h : Synthesis flash s) : s.extent ≤ 128/31 := by
  have correction := extent_from_crude_CO h
  have nonnegative := (h.physical .co).2.1
  grind

-- Pressure constraints before choosing the nominal operating point.
def PressureLoop (p : Rat) : Prop := p = min 50 p ∧ 20 ≤ p

theorem pressure_underdetermined :
    PressureLoop 30 ∧ PressureLoop 50 ∧ (30 : Rat) ≠ 50 := by
  unfold PressureLoop
  decide

end Flowsheet
