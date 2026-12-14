use flowsheet_core::UnitSpec;
use flowsheet_core::units::separator_sizing::VaporVelocityBasis;
use flowsheet_core::units::simple_logical::TankGeometry;
use flowsheet_core::units::{MultiphaseSpec, SimpleLogicalSpec};

/// Missing fields in enabled vessel sizing screens. These inputs are required
/// by the sizing estimates, independently of the process solve.
pub(in crate::panels) fn missing_fields(spec: &UnitSpec) -> Vec<&'static str> {
    let mut fields = Vec::new();
    let mut require = |label, missing| {
        if missing {
            fields.push(label);
        }
    };
    match spec {
        UnitSpec::Separator {
            sizing: Some(basis),
            ..
        } => {
            match basis.vapor_velocity {
                VaporVelocityBasis::AllowableVelocityMps(value) => {
                    require("Allowable vapor velocity", value.is_none());
                }
                VaporVelocityBasis::SoudersBrownKMps(value) => {
                    require("Design K", value.is_none());
                }
            }
            require("Liquid holdup time", basis.liquid_holdup_s.is_none());
            require(
                "Liquid operating fraction",
                basis.liquid_operating_fraction.is_none(),
            );
        }
        UnitSpec::Multiphase(MultiphaseSpec::Decanter(spec)) => {
            if let Some(basis) = spec.sizing {
                require("Continuous liquid", basis.continuous_phase.is_none());
                require(
                    "Design settling or rising speed",
                    basis.settling_velocity_m_s.is_none(),
                );
                require("Light liquid holdup time", basis.light_holdup_s.is_none());
                require("Heavy liquid holdup time", basis.heavy_holdup_s.is_none());
                require("Design load factor", basis.load_factor.is_none());
                require("Interface area factor", basis.area_factor.is_none());
            }
        }
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Tank(spec)) => {
            if let Some(basis) = spec.sizing {
                require("Storage / hold-up interval", basis.interval_s.is_none());
                require(
                    "Working fill fraction",
                    basis.working_fill_fraction.is_none(),
                );
                if let Some(TankGeometry::VerticalFlatEndCylinder { inside_diameter_m }) =
                    basis.geometry
                {
                    require("Inside diameter", inside_diameter_m.is_none());
                }
            }
        }
        UnitSpec::ConversionReactor {
            sizing: Some(basis),
            ..
        } => {
            require("Nominal residence time", basis.residence_time_s.is_none());
        }
        UnitSpec::YieldReactor {
            sizing: Some(basis),
            ..
        } => {
            require(
                "Inlet-based residence time",
                basis.residence_time_s.is_none(),
            );
        }
        _ => {}
    }
    fields
}
