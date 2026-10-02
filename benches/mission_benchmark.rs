use criterion::{criterion_group, criterion_main, Criterion};
use hirebridge::mission::{MissionEvaluator, Mission, MissionType, Difficulty};
use hirebridge::claim::VerificationStatus;

fn mission_evaluator_add(c: &mut Criterion) {
    c.bench_function("mission_evaluator_add", |b| {
        let mut evaluator = MissionEvaluator::new();
        b.iter(|| {
            let mission = Mission {
                id: format!("mission-{}", criterion::black_box(0)),
                title: "Benchmark Mission".to_string(),
                description: "A benchmark test mission".to_string(),
                mission_type: MissionType::StrategicPlanning,
                difficulty: Difficulty::Medium,
                duration_minutes: 60,
                success_criteria: vec!["completed".to_string()],
                failure_criteria: vec!["failed".to_string()],
            };
            evaluator.add_mission(mission);
        })
    });
}

fn mission_evaluator_evaluate(c: &mut Criterion) {
    let mut evaluator = MissionEvaluator::new();
    let mission = Mission {
        id: "bench-mission".to_string(),
        title: "Benchmark Mission".to_string(),
        description: "A benchmark test mission".to_string(),
        mission_type: MissionType::StrategicPlanning,
        difficulty: Difficulty::Medium,
        duration_minutes: 60,
        success_criteria: vec!["completed".to_string()],
        failure_criteria: vec!["failed".to_string()],
    };
    evaluator.add_mission(mission);

    c.bench_function("mission_evaluator_evaluate", |b| {
        b.iter(|| {
            evaluator.evaluate(
                "bench-mission",
                "cand-1",
                "completed successfully with a longer output that exceeds threshold",
            )
        })
    });
}

criterion_group!(benches, mission_evaluator_add, mission_evaluator_evaluate);
criterion_main!(benches);
