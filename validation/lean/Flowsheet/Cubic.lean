import Std

namespace Flowsheet

-- f is the cubic value, s its slope, and c half its second derivative.
-- The guide can use a single division on a regular Halley step. This
-- identity does not assert that floating-point intermediates are finite.
theorem halley_correction (f s c : Rat) (hs : s ≠ 0)
    (hd : s * s - f * c ≠ 0) :
    (f / s) / (1 - (f / s) * c / s) = f * s / (s * s - f * c) := by
  have hn : 1 - (f / s) * c / s ≠ 0 := by grind
  grind

end Flowsheet
