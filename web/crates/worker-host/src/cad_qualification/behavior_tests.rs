use super::*;

#[test]
fn directed_arithmetic_never_rounds_below_the_exact_result() {
    // Exactly representable results stay exact; inexact ones round up one ULP.
    assert_eq!(add_up(0.5, 0.25), 0.75);
    assert_eq!(add_down(0.5, 0.25), 0.75);
    assert_eq!(mul_up(3.0, 4.0), 12.0);
    assert_eq!(mul_up(0.0, 7.0), 0.0);
    let inexact_sum = 0.1 + 0.2;
    assert!(add_up(0.1, 0.2) >= inexact_sum);
    assert!(add_down(0.1, 0.2) <= add_up(0.1, 0.2));
    let inexact_product = 0.1 * 0.1;
    assert!(mul_up(0.1, 0.1) >= inexact_product);
    assert!(mul_up(0.1, 0.1) <= inexact_product.next_up());
    // The subnormal path compares integer significands instead of using FMA.
    let tiny = f64::from_bits(1);
    assert_eq!(
        mul_up(tiny, 0.5),
        tiny,
        "a product rounded to zero is lifted to the next value"
    );
    assert_eq!(mul_up(tiny, 2.0), 2.0 * tiny);
    assert_eq!(mul_up(f64::MAX, 2.0), f64::INFINITY);
}

#[test]
fn error_budget_is_half_the_span_plus_both_producer_errors() {
    assert_eq!(pair_error_budget(-1.0, 1.0, 0.25, 0.5), 1.75);
    assert!(pair_error_budget(0.0, 0.1, 0.0, 0.0) >= 0.05);
}

#[test]
fn enclosure_compares_the_exact_sum_of_contributions() {
    assert!(encloses_sum(1.0, &[0.5, 0.5]));
    assert!(!encloses_sum(1.0, &[0.5, 0.5_f64.next_up()]));
    assert!(!encloses_sum(1.0, &[f64::INFINITY]));
    assert!(encloses_sum(0.0, &[]));
    assert!(encloses_scaled_plus_rounding(1.0, 0.5, 1.0, 0.25));
    assert!(!encloses_scaled_plus_rounding(0.5, 0.5, 1.0, 0.25));
    assert!(!encloses_scaled_plus_rounding(1.0, f64::INFINITY, 2.0, 0.0));
    // A product that underflows still counts its smallest representable bound.
    assert!(encloses_scaled_plus_rounding(1.0, 1e-200, 1e-200, 0.0));
    assert!(!encloses_scaled_plus_rounding(0.0, 1e-200, 1e-200, 0.0));
}
