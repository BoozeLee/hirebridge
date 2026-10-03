use clap::{Parser, Subcommand};
use hirebridge::claim::{Claim, VerificationStatus};
use hirebridge::config::Config;
use hirebridge::db::Database;
use hirebridge::github::GitHubClient;
use hirebridge::harness::{ExpectedOutcome, Harness, Task};
use hirebridge::mission::{Difficulty, Mission, MissionEvaluator, MissionType};
use hirebridge::profdev::{
    CompetencyGap, CompetencyProfile, ProfessionalDevEngine, ResourceType, SkillLevel,
    SkillProficiency,
};
use hirebridge::serve::start_server;
use hirebridge::tamper::TamperDetector;
use hirebridge::team::{CommunicationStyle, TeamBuilder, TeamChallenge, TeamMember};
use hirebridge::verify::Verifier;

#[derive(Parser)]
#[command(name = "hirebridge")]
#[command(about = "AI-powered hiring verification tool")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Submit a claim for verification
    Claim {
        text: String,
        #[arg(long)]
        repo: Option<String>,
        #[arg(long)]
        candidate: String,
        /// Command that proves the claim. Repeat for each check.
        #[arg(long = "verify", value_name = "COMMAND")]
        verify: Vec<String>,
        /// Substring each command's output must contain, paired by position
        /// with --verify. Omit to check exit codes only.
        #[arg(long = "expect", value_name = "TEXT", requires = "verify")]
        expect: Vec<String>,
        /// Per-command timeout in seconds.
        #[arg(long, default_value = "60")]
        timeout: u64,
    },
    /// Verify a claim
    Verify {
        claim_id: String,
        #[arg(long)]
        clean_clone: bool,
    },
    /// List verified claims
    Claims {
        #[arg(long)]
        candidate: Option<String>,
        #[arg(long)]
        status: Option<String>,
    },
    /// Generate a report
    Report {
        candidate_id: String,
        #[arg(long, default_value = "json")]
        format: String,
    },
    /// Run tamper detection
    Tamper { claim_id: String },
    /// Compare candidates
    Compare {
        candidate_a: String,
        candidate_b: String,
    },
    /// Execute a task in sandbox
    Task {
        #[arg(short, long)]
        title: String,
        #[arg(short, long)]
        description: String,
        #[arg(long)]
        repo: Option<String>,
        #[arg(long, num_args = 1..)]
        setup: Vec<String>,
        #[arg(long, num_args = 1..)]
        verify: Vec<String>,
        #[arg(long, default_value = "60")]
        timeout: u64,
        #[arg(long)]
        candidate: String,
        #[arg(long, default_value = "pass")]
        outcome: String,
        #[arg(long)]
        expected: Option<String>,
        #[arg(long, default_value = "0")]
        exit_code: i32,
    },
    /// Form a team from candidates
    Team {
        #[arg(short, long)]
        challenge: String,
        #[arg(long, num_args = 1..)]
        candidates: Vec<String>,
    },
    /// Assess candidate collaboration
    Assess {
        #[arg(long)]
        candidate: String,
        #[arg(long)]
        collaboration: u8,
        #[arg(long)]
        leadership: u8,
        #[arg(long)]
        style: String,
    },
    /// Evaluate a mission
    Mission {
        #[arg(short, long)]
        title: String,
        #[arg(long, default_value = "strategic")]
        mtype: String,
        #[arg(long, default_value = "medium")]
        difficulty: String,
        #[arg(long)]
        candidate: String,
        #[arg(long)]
        output: String,
    },
    /// Analyze competency gaps
    AssessCandidate {
        #[arg(long)]
        candidate: String,
        #[arg(long, num_args = 1..)]
        skills: Vec<String>,
        #[arg(long)]
        role: String,
    },
    /// Generate a learning plan
    LearningPlan {
        #[arg(long)]
        candidate: String,
        #[arg(long, num_args = 1..)]
        gaps: Vec<String>,
    },
    /// Find mentorship matches
    MentorMatch {
        #[arg(long)]
        candidate: String,
        #[arg(long, num_args = 1..)]
        skills: Vec<String>,
    },
    /// Sync with GitHub
    GitHubSync {
        #[arg(long)]
        candidate: String,
        #[arg(long)]
        repo: String,
        #[arg(long)]
        email: String,
    },
    /// Start web dashboard server
    Serve {
        #[arg(long)]
        addr: Option<String>,
    },
}

fn main() -> anyhow::Result<()> {
    let config = Config::from_env();
    let log_level = config.log_level.as_str();

    tracing_subscriber::fmt()
        .json()
        .with_max_level(match log_level {
            "debug" => tracing::Level::DEBUG,
            "warn" => tracing::Level::WARN,
            "error" => tracing::Level::ERROR,
            _ => tracing::Level::INFO,
        })
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Claim {
            text,
            repo,
            candidate,
            verify,
            expect,
            timeout,
        } => {
            if expect.len() > verify.len() {
                anyhow::bail!(
                    "--expect was given {} time(s) but --verify {} time(s); \
                     each --expect pairs with the --verify at the same position",
                    expect.len(),
                    verify.len()
                );
            }
            let config = Config::from_env();
            let mut claim = Claim::new(&candidate, &text, repo.as_deref());
            for (i, command) in verify.iter().enumerate() {
                claim.add_command(command, expect.get(i).map(|s| s.as_str()), timeout);
            }
            claim.status = VerificationStatus::Pending;
            let db = Database::new(&config.db_path)?;
            db.insert_claim(&claim)?;
            println!("Claim submitted: {}", claim.id);
            println!(
                "  {} verification command(s) will run; verify it with: hirebridge verify {}",
                claim.verification_commands.len(),
                claim.id
            );
        }
        Commands::Verify {
            claim_id,
            clean_clone: _,
        } => {
            let config = Config::from_env();
            let verifier = Verifier::new();
            let db = Database::new(&config.db_path)?;
            // By claim id and at any status: the claim is still Pending here,
            // so a status='Pass' filter could never find it.
            let claim = db
                .get_claim(&claim_id)?
                .ok_or_else(|| anyhow::anyhow!("Claim not found: {claim_id}"))?;
            let result = verifier.verify(&claim)?;
            println!("Verification result: {:?}", result.status);
            for evidence in &result.evidence {
                println!(
                    "  {}: {} (exit {})",
                    evidence.command,
                    evidence.output.trim(),
                    evidence.exit_code
                );
            }
            let evidence_json = serde_json::to_string(&result.evidence).unwrap_or_default();
            db.record_verification(&claim.id, &result.status.to_string(), &evidence_json)?;
            println!("Result recorded for claim {}", claim.id);
        }
        Commands::Claims {
            candidate,
            status: _,
        } => {
            let db = Database::new(&Config::from_env().db_path)?;
            if let Some(ref c) = candidate {
                let claims = db.get_verified_claims(c)?;
                for claim in claims {
                    println!("{}: {} — {:?}", claim.id, claim.claim_text, claim.status);
                }
            } else {
                println!("Please provide a candidate ID with --candidate");
            }
        }
        Commands::Report {
            candidate_id,
            format: _,
        } => {
            let db = Database::new(&Config::from_env().db_path)?;
            let claims = db.get_verified_claims(&candidate_id)?;
            let stats = db.get_candidate_stats(&candidate_id)?;
            println!("Candidate: {}", candidate_id);
            println!("Claims: {}", stats.0);
            println!("Pass: {}", stats.1);
            println!("Fail: {}", stats.2);
            for claim in claims {
                println!("  {}: {}", claim.id, claim.claim_text);
            }
        }
        Commands::Tamper { claim_id } => {
            let detector = TamperDetector::new();
            let db = Database::new(&Config::from_env().db_path)?;
            let claim = db
                .get_claim(&claim_id)?
                .ok_or_else(|| anyhow::anyhow!("Claim not found: {claim_id}"))?;
            let result = detector.run_tamper_suite(&claim)?;
            println!(
                "Tamper suite: caught {caught} of {applied} applied mutations ({rate:.0}% detection)",
                caught = result.caught,
                applied = result.applied,
                rate = result.detection_rate() * 100.0,
            );
            println!("  attempted:         {}", result.total);
            println!(
                "  inapplicable:     {} (target already in the mutated state)",
                result.inapplicable
            );
            println!("  went undetected: {}", result.undetected);
            if result.undetected > 0 {
                println!(
                    "  the claim's verification commands do not read every tracked file, so \
                     tampering with the rest of the repo would go unnoticed"
                );
            }
        }
        Commands::Compare {
            candidate_a,
            candidate_b,
        } => {
            let db = Database::new(&Config::from_env().db_path)?;
            let stats_a = db.get_candidate_stats(&candidate_a)?;
            let stats_b = db.get_candidate_stats(&candidate_b)?;
            println!(
                "Candidate A ({}): {} claims, {} pass, {} fail",
                candidate_a, stats_a.0, stats_a.1, stats_a.2
            );
            println!(
                "Candidate B ({}): {} claims, {} pass, {} fail",
                candidate_b, stats_b.0, stats_b.1, stats_b.2
            );
        }
        Commands::Task {
            title,
            description,
            repo,
            setup,
            verify,
            timeout,
            candidate,
            outcome,
            expected,
            exit_code,
        } => {
            let harness = Harness::new(timeout);
            let expected_outcome = match outcome.as_str() {
                "exit" => ExpectedOutcome::ExitCode(exit_code),
                "both" => ExpectedOutcome::Both(expected.unwrap_or_default(), exit_code),
                _ => ExpectedOutcome::Pass(expected.unwrap_or_default()),
            };
            let task = Task {
                id: format!("task-{}", chrono::Utc::now().timestamp()),
                title,
                description,
                repo_url: repo,
                setup_commands: setup,
                verify_commands: verify,
                timeout_seconds: timeout,
                expected_outcome,
            };
            let result = harness.execute_task(&task, &candidate)?;
            println!("Task result: {:?}", result.status);
            println!("Duration: {}s", result.duration_seconds);
            for e in &result.evidence {
                println!(
                    "  {}: exit {} — {}",
                    e.command,
                    e.exit_code,
                    e.output.trim()
                );
            }
        }
        Commands::Team {
            challenge,
            candidates,
        } => {
            let mut builder = TeamBuilder::new();
            for candidate_id in &candidates {
                let member = TeamMember {
                    candidate_id: candidate_id.clone(),
                    name: candidate_id.clone(),
                    role: "Contributor".to_string(),
                    skills: vec!["Rust".to_string(), "TypeScript".to_string()],
                    communication_style: CommunicationStyle::Direct,
                    leadership_score: 5,
                    collaboration_score: 7,
                };
                builder.add_member(member);
            }
            let challenge_obj = TeamChallenge {
                id: challenge.clone(),
                title: "Team Challenge".to_string(),
                description: "Collaborative task".to_string(),
                required_skills: vec!["Rust".to_string()],
                min_members: 2,
                max_members: 4,
                duration_minutes: 60,
            };
            builder.add_challenge(challenge_obj);
            let challenge_id = challenge.clone();
            let team = builder
                .form_team(&challenge_id)
                .ok_or_else(|| anyhow::anyhow!("Failed to form team"))?;
            println!("Team formed: {} members", team.members.len());
            println!("Compatibility score: {:.2}", team.compatibility_score);
            for (id, role) in &team.role_assignment {
                println!("  {}: {}", id, role);
            }
        }
        Commands::Assess {
            candidate,
            collaboration,
            leadership,
            style,
        } => {
            let style_str = style.clone();
            let style_enum = match style_str.as_str() {
                "analytical" => CommunicationStyle::Analytical,
                "creative" => CommunicationStyle::Creative,
                "structured" => CommunicationStyle::Structured,
                "adaptive" => CommunicationStyle::Adaptive,
                _ => CommunicationStyle::Direct,
            };
            let _member = TeamMember {
                candidate_id: candidate.clone(),
                name: candidate.clone(),
                role: "Contributor".to_string(),
                skills: vec!["Rust".to_string(), "TypeScript".to_string()],
                communication_style: style_enum,
                leadership_score: leadership,
                collaboration_score: collaboration,
            };
            println!("Assessed: {}", candidate);
            println!("  Collaboration: {}", collaboration);
            println!("  Leadership: {}", leadership);
            println!("  Style: {:?}", style);
        }
        Commands::Mission {
            title,
            mtype,
            difficulty,
            candidate,
            output,
        } => {
            let mut evaluator = MissionEvaluator::new();
            let mtype_enum = match mtype.as_str() {
                "crisis" => MissionType::CrisisManagement,
                "innovation" => MissionType::Innovation,
                "crossfunctional" => MissionType::CrossFunctional,
                _ => MissionType::StrategicPlanning,
            };
            let difficulty_enum = match difficulty.as_str() {
                "easy" => Difficulty::Easy,
                "hard" => Difficulty::Hard,
                "expert" => Difficulty::Expert,
                _ => Difficulty::Medium,
            };
            let mission_id = format!("mission-{}", chrono::Utc::now().timestamp());
            let mission = Mission {
                id: mission_id.clone(),
                title: title.clone(),
                description: format!(
                    "{:?} mission at {:?} difficulty",
                    mtype_enum, difficulty_enum
                ),
                mission_type: mtype_enum,
                difficulty: difficulty_enum,
                duration_minutes: 60,
                success_criteria: vec![title.clone()],
                failure_criteria: vec!["fail".to_string()],
            };
            evaluator.add_mission(mission);
            let result = evaluator.evaluate(&mission_id, &candidate, &output)?;
            println!("Mission result: {:?}", result.status);
            println!("Success criteria met: {:?}", result.success_criteria_met);
            println!("Failure criteria met: {:?}", result.failure_criteria_met);
            println!(
                "Adaptive challenge triggered: {}",
                result.adaptive_challenge_triggered
            );
        }
        Commands::AssessCandidate {
            candidate,
            skills,
            role,
        } => {
            let engine = ProfessionalDevEngine::new();
            let required_skills: Vec<SkillProficiency> = skills
                .iter()
                .map(|s| SkillProficiency {
                    name: s.clone(),
                    level: SkillLevel::Intermediate,
                    years_experience: 1.0,
                })
                .collect();
            let profile = CompetencyProfile {
                candidate_id: candidate.clone(),
                skills: vec![
                    SkillProficiency {
                        name: "Rust".to_string(),
                        level: SkillLevel::Advanced,
                        years_experience: 3.0,
                    },
                    SkillProficiency {
                        name: "TypeScript".to_string(),
                        level: SkillLevel::Intermediate,
                        years_experience: 2.0,
                    },
                ],
                experience_years: 4.0,
                certifications: vec!["Rust Certified".to_string()],
                role_target: role.clone(),
            };
            let evidence = engine.assess_candidate(&profile, &required_skills);
            println!("Assessment for: {}", candidate);
            println!("Role target: {}", role);
            println!("Exit code: {}", evidence.exit_code);
            println!("{}", evidence.output);
        }
        Commands::LearningPlan { candidate, gaps } => {
            let engine = ProfessionalDevEngine::new();
            let gap_list: Vec<CompetencyGap> = gaps
                .iter()
                .map(|g| CompetencyGap {
                    skill_name: g.clone(),
                    required_level: SkillLevel::Intermediate,
                    current_level: SkillLevel::Beginner,
                    gap_magnitude: 2,
                })
                .collect();
            let plan = engine.generate_learning_plan(&candidate, gap_list);
            println!("Learning plan for: {}", candidate);
            println!("Total duration: {} minutes", plan.total_duration_minutes);
            for resource in &plan.resources {
                println!(
                    "  [{}] {} ({} min)",
                    match resource.resource_type {
                        ResourceType::Video => "video",
                        ResourceType::Article => "article",
                        ResourceType::Interactive => "interactive",
                        ResourceType::Quiz => "quiz",
                        ResourceType::Project => "project",
                    },
                    resource.title,
                    resource.duration_minutes
                );
            }
        }
        Commands::MentorMatch { candidate, skills } => {
            let engine = ProfessionalDevEngine::new();
            let gaps: Vec<CompetencyGap> = skills
                .iter()
                .map(|s| CompetencyGap {
                    skill_name: s.clone(),
                    required_level: SkillLevel::Advanced,
                    current_level: SkillLevel::Beginner,
                    gap_magnitude: 2,
                })
                .collect();
            let matches = engine.find_mentors(&gaps);
            println!("Mentorship matches for: {}", candidate);
            for m in &matches {
                println!("  {} (score: {:.2})", m.mentor_name, m.match_score);
                println!("    Shared skills: {:?}", m.shared_skills);
                println!("    Focus: {}", m.recommended_focus);
            }
        }
        Commands::GitHubSync {
            candidate,
            repo,
            email,
        } => {
            let client = GitHubClient::new()?;
            let db = Database::new(&Config::from_env().db_path)?;
            let claims = db.get_verified_claims(&candidate)?;

            if claims.is_empty() {
                eprintln!("No claims found for candidate: {}", candidate);
                return Ok(());
            }

            let claim = &claims[0];
            let runtime = tokio::runtime::Runtime::new()?;
            let commits = runtime.block_on(client.fetch_commits(&repo, &email))?;
            let prs = runtime.block_on(client.fetch_pr_history(&repo, &email))?;

            let evidence = client.verify_repo_activity(claim, &commits);
            println!("GitHub sync for: {}", candidate);
            println!("Commits: {}", commits.len());
            println!("PRs: {}", prs.len());
            println!(
                "Verification: {}",
                if evidence.exit_code == 0 {
                    "PASS"
                } else {
                    "FAIL"
                }
            );
            for commit in &commits {
                println!(
                    "  {} — {}",
                    &commit.sha[..7],
                    commit.commit.message.lines().next().unwrap_or("")
                );
            }
        }
        Commands::Serve { addr } => {
            let config = Config::from_env();
            let addr_str = addr.unwrap_or_else(|| config.server_addr.clone());
            let addr: std::net::SocketAddr = addr_str.parse()?;
            tracing::info!("HireBridge starting at {}", addr);
            tracing::info!(config = ?config.to_map(), "configuration");
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(start_server(config.db_path, addr));
        }
    }
    Ok(())
}
