//! Experimental comparisons for Item 95. See validation/columns/sieve-tray-hydraulics.md.

use std::f64::consts::PI;

use flowsheet_core::units::columns::sieve_tray::{SieveTrayGeometry, SieveTrayOperatingPoint};

const AIR_DENSITY: f64 = 1.204;
const WATER_DENSITY: f64 = 998.0;

fn point(
    geometry: SieveTrayGeometry,
    gas_reference_area_m2: f64,
    f_factor: f64,
    weir_load_m3_m_h: f64,
) -> SieveTrayOperatingPoint {
    SieveTrayOperatingPoint {
        liquid_flow_m3_s: weir_load_m3_m_h * geometry.weir_length_m / 3600.0,
        vapor_flow_m3_s: f_factor * gas_reference_area_m2 / AIR_DENSITY.sqrt(),
        liquid_density_kg_m3: WATER_DENSITY,
        vapor_density_kg_m3: AIR_DENSITY,
        surface_tension_n_m: 0.072,
        relative_froth_density: 0.25,
        liquid_residence_s: 2.0,
        minimum_vapor_velocity_m_s: 0.1,
        flood_vapor_velocity_m_s: 4.0,
    }
}

fn main() -> Result<(), String> {
    let hole_fraction = 0.057;
    let schulz = SieveTrayGeometry {
        bubbling_area_m2: 0.139,
        hole_area_fraction: hole_fraction,
        // Equivalent triangular pitch for the reported opening and hole diameter.
        hole_pitch_m: 0.011 * (PI / (2.0 * 3.0_f64.sqrt() * hole_fraction)).sqrt(),
        weir_length_m: 0.240,
        weir_height_m: 0.050,
        discharge_coefficient: 1.0,
    };
    println!("Schulz 2020, Pa. Errors are model minus reference.");
    println!(
        "F,Qg_m3_s,Ql_m3_s,dry_ref,dry_model,dry_error,wet_increment_ref,head_model,residual_model,increment_error,total_ref,total_model,total_error"
    );
    for (f, dry_ref, total_ref) in [(1.0, 130.0, 580.0), (1.5, 280.0, 920.0)] {
        let dry_point = point(schulz, schulz.bubbling_area_m2, f, 0.0);
        let dry = schulz
            .dry_pressure_drop_pa(dry_point.vapor_flow_m3_s, dry_point.vapor_density_kg_m3)?;
        let wet_point = point(schulz, schulz.bubbling_area_m2, f, 10.0);
        let wet = schulz.rate(wet_point)?;
        let head = wet.pressure_drop_pa - wet.dry_pressure_drop_pa;
        let increment_ref = total_ref - dry_ref;
        println!(
            "{f:.2},{:.9},{:.9},{dry_ref:.2},{dry:.2},{:.2},{increment_ref:.2},{head:.2},0,{:.2},{total_ref:.2},{:.2},{:.2}",
            wet_point.vapor_flow_m3_s,
            wet_point.liquid_flow_m3_s,
            dry - dry_ref,
            wet.pressure_drop_pa - dry - increment_ref,
            wet.pressure_drop_pa,
            wet.pressure_drop_pa - total_ref,
        );
    }

    let dresden = SieveTrayGeometry {
        bubbling_area_m2: 0.44,
        hole_area_fraction: 0.1355,
        hole_pitch_m: 0.012,
        weir_length_m: 0.465,
        weir_height_m: 0.020,
        discharge_coefficient: 1.0,
    };
    let shell_area = PI * 0.8_f64.powi(2) / 4.0;
    println!(
        "Vishwakarma, Tables 4.1-4.2. Reported F basis unresolved; both area scenarios follow."
    );
    println!(
        "area_basis,F,weir_load,Qg_m3_s,Ql_m3_s,head_ref_mm,head_model_mm,head_error_mm,weeping_ref_L_h,weeping_model_L_h,dry_model_Pa,head_model_Pa,residual_model_Pa,total_model_Pa"
    );
    for (basis, area) in [
        ("bubbling", dresden.bubbling_area_m2),
        ("shell", shell_area),
    ] {
        for (f, load, head_ref, weeping_ref) in [
            (1.77, 2.15, 7.76, 148.36),
            (1.77, 4.30, 9.49, 244.46),
            (1.77, 6.45, 10.35, 474.28),
            (2.05, 2.15, 8.40, 20.73),
            (2.05, 4.30, 9.92, 41.75),
            (2.05, 6.45, 10.92, 89.60),
        ] {
            let operating_point = point(dresden, area, f, load);
            let wet = dresden.rate(operating_point)?;
            let head_mm = 1000.0 * wet.clear_liquid_height_m;
            println!(
                "{basis},{f:.2},{load:.2},{:.9},{:.9},{head_ref:.2},{head_mm:.2},{:.2},{weeping_ref:.2},N/A,{:.2},{:.2},0,{:.2}",
                operating_point.vapor_flow_m3_s,
                operating_point.liquid_flow_m3_s,
                head_mm - head_ref,
                wet.dry_pressure_drop_pa,
                wet.pressure_drop_pa - wet.dry_pressure_drop_pa,
                wet.pressure_drop_pa,
            );
        }
    }
    Ok(())
}
