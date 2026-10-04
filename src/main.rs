use clap::{Parser, Subcommand};
use hirebridge::claim::{Claim, VerificationStatus};
use hirebridge::config::Config;
use hirebridge::db::Database;
use hirebridge::github::GitHubClient;
use hirebridge::harness::{ExpectedOutcome, Harness, Task};
use hirebridge::serve::start_server;
use hirebridge::tamper::TamperDetector;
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
