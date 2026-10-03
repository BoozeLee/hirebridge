use criterion::{criterion_group, criterion_main, Criterion};
use hirebridge::claim::{Claim, VerificationStatus};

fn claim_creation(c: &mut Criterion) {
    c.bench_function("claim_new", |b| {
        b.iter(|| {
            Claim::new(
                "cand-1",
                "I know Rust and have 5 years experience",
                Some("https://github.com/test/repo"),
            )
        })
    });
}

fn claim_checksum(c: &mut Criterion) {
    let claim = Claim::new(
        "cand-1",
        "I know Rust",
        Some("https://github.com/test/repo"),
    );
    c.bench_function("claim_checksum", |b| b.iter(|| claim.compute_checksum()));
}

fn claim_status_default(c: &mut Criterion) {
    c.bench_function("verification_status_default", |b| {
        b.iter(VerificationStatus::default)
    });
}

criterion_group!(
    benches,
    claim_creation,
    claim_checksum,
    claim_status_default
);
criterion_main!(benches);
