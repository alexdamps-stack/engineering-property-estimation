import Std

/- From validation/lean run lake build.
   Component rates in mol/s, temperatures in K, pressures in bar.
   The examples use exact rationals. The nonlinear specification is
   parameterized by its scalar type and property relations. -/
namespace Flowsheet

-- A common positive multiplier preserves each inlet + generation = outlet
-- equation, including signed duty terms and fixed-conversion generation.
theorem scale_balance (k inlet extent coeff outlet : Rat)
    (h : inlet + coeff * extent = outlet) :
    k * inlet + coeff * (k * extent) = k * outlet := by
  grind

theorem scale_fraction (k n total : Rat) (hk : k > 0) (_ht : total > 0) :
    (k * n) / (k * total) = n / total := by
  grind

-- If the complete return map scales, so does a closed recycle, without
-- assuming that the fixed point is unique.
theorem scale_recycle {X : Type} (scale : X → X) (F : X → X → X)
    (homogeneous : ∀ f r, F (scale f) (scale r) = scale (F f r))
    (feed tear : X) (closed : F feed tear = tear) :
    F (scale feed) (scale tear) = scale tear := by
  rw [homogeneous, closed]

-- B v is the component return after reaction and splitting. The phase
-- relation can include stability. This proves elimination, not existence.
theorem eliminate_liquid {I : Type} (f v : I → Rat)
    (B : (I → Rat) → I → Rat) (phase : (I → Rat) → (I → Rat) → Prop) :
    (∃ l, (∀ i, l i + v i = f i + B v i) ∧ phase v l) ↔
      phase v (fun i => f i - (v i - B v i)) := by
  constructor
  · rintro ⟨l, balance, h⟩
    have eq : l = fun i => f i - (v i - B v i) := by
      funext i
      specialize balance i
      grind
    rw [← eq]
    exact h
  · intro h
    exact ⟨_, fun i => by grind, h⟩

-- One row of the damped update, with db = (B dv)_i. Moving the
-- liquid incrementally preserves balance for every step length.
theorem phase_step_balance (f b l v db dv α : Rat)
    (balance : l + v = f + b) :
    (l - α * (dv - db)) + (v + α * dv) = f + (b + α * db) := by
  grind

def Recycle (fresh fraction returned : Rat) : Prop :=
  returned = fraction * (fresh + returned)

theorem recycle_balance (f a r : Rat) :
    Recycle f a r ↔ (1 - a) * r = a * f := by
  unfold Recycle
  constructor <;> intro h <;> grind

theorem recycle_formula (f a r : Rat) (ha : a ≠ 1) :
    Recycle f a r ↔ r = a * f / (1 - a) := by
  rw [recycle_balance]
  have hn : 1 - a ≠ 0 := by grind
  constructor <;> intro h <;> grind

theorem recycle_unique (f a r s : Rat) (ha : a ≠ 1)
    (hr : Recycle f a r) (hs : Recycle f a s) : r = s := by
  unfold Recycle at *
  grind

theorem total_return_impossible (f : Rat) (hf : 0 < f) :
    ¬ ∃ r, Recycle f 1 r := by
  rintro ⟨r, hr⟩
  rw [recycle_balance] at hr
  grind

theorem half_return (r : Rat) : Recycle 100 (1/2) r ↔ r = 100 := by
  unfold Recycle
  constructor <;> intro h <;> grind

theorem nitrogen (r : Rat) : Recycle 2 (99/100) r ↔ r = 198 := by
  unfold Recycle
  constructor <;> intro h <;> grind

def TwoLoops (q r₁ r₂ : Rat) : Prop :=
  q = 100 + r₁ + r₂ ∧ r₁ = q / 2 ∧ r₂ = (q - r₁) / 4

theorem two_loops (q r₁ r₂ : Rat) :
    TwoLoops q r₁ r₂ ↔ q = 800/3 ∧ r₁ = 400/3 ∧ r₂ = 100/3 := by
  unfold TwoLoops
  constructor <;> intro h <;> grind

-- One component row of a fixed conversion. The coefficient includes the
-- signed stoichiometric ratio and the specified conversion of the key.
theorem conversion_perturbation (n key dn dkey coefficient : Rat) :
    ((n + dn) + coefficient * (key + dkey)) - (n + coefficient * key) =
      dn + coefficient * dkey := by
  grind

-- A reaction with prescribed molar extent contributes only to the
-- constant term of the return map, including for negative stoichiometry.
theorem fixed_extent_perturbation (n dn ν ξ : Rat) :
    ((n + dn) + ν * ξ) - (n + ν * ξ) = dn := by
  grind

-- A frozen split is exact for a constant affine gain. For a changing
-- recovery the new residual is exactly the error of this linear model.
theorem chord_residual (F : Rat → Rat) (x dx a : Rat)
    (hstep : (1 - a) * dx = F x - x) :
    F (x + dx) - (x + dx) = F (x + dx) - (F x + a * dx) := by
  grind

-- Depth-one mixing is exact on one affine mode if the two residuals
-- differ. This is a sufficient condition, not a nonlinear convergence claim.
theorem extrapolate_one_mode (a b x y z β : Rat)
    (hy : y = a * x + b) (hz : z = a * y + b)
    (hmix : z - y + β * ((z - y) - (y - x)) = 0) :
    z + β * (z - y) = a * (z + β * (z - y)) + b := by
  grind

-- A uniform return after fixed conversion has effective key gain a*(1-X).
theorem conversion_key (f a X r : Rat) (h : a * (1 - X) ≠ 1) :
    r = a * ((f + r) - X * (f + r)) ↔
      r = a * (1 - X) * f / (1 - a * (1 - X)) := by
  rw [← recycle_formula f (a * (1 - X)) r h]
  unfold Recycle
  constructor <;> intro heq <;> grind

-- A selective outlet renormalizes mole fractions but multiplies the absolute
-- component rate by its own recovery. The outlet must have positive flow.
theorem selective_rate (flow y recovery share : Rat) (h : 0 < share) :
    (flow * share) * (y * recovery / share) = flow * y * recovery := by
  have hn : share ≠ 0 := by grind
  grind

-- Only for the simplified methanol case where all residual CO enters the vapor.
theorem ideal_CO (m ξ : Rat) :
    (m = 64/5 + 3/10 * (m - ξ) ∧ ξ = m/4) ↔
    (m = 512/31 ∧ ξ = 128/31) := by
  constructor <;> intro h <;> grind

-- A cut flowsheet has a tear map F and downstream calculation G. If G
-- cannot influence F, evaluating it only on the final iterate leaves the
-- entire sequence of tear guesses unchanged. This assumes total functions.
theorem deferred_outputs {T Y : Type} (F : T → T) (G : T → Y)
    (x : T) (n : Nat) :
    Nat.repeat (fun p : T × Y => (F p.1, G (F p.1))) n (x, G x) =
      (Nat.repeat F n x, G (Nat.repeat F n x)) := by
  induction n generalizing x with
  | zero => rfl
  | succ n ih =>
    simp [Nat.repeat, ih]

-- k ordinary substitutions from an empty tear.
def iterate (f a : Rat) : Nat → Rat
  | 0 => 0
  | k + 1 => a * (f + iterate f a k)

theorem exact_error (f a r : Rat) (hr : Recycle f a r) (k : Nat) :
    r - iterate f a k = a ^ k * r := by
  unfold Recycle at hr
  induction k with
  | zero => simp [iterate]; grind
  | succ k ih =>
    rw [iterate, Rat.pow_succ]
    grind

end Flowsheet
