//! `mtm-api staff ...`: accounts are made here until the ERP provides them (ADR-027).
//! The password is read from MTM_STAFF_PASSWORD, or else from the first line of standard input,
//! so that it is not seen in the process list.

use anyhow::{Context, Result, bail};
use common::AppConfig;
use database::staff::{self, AddStaff, GroupRef, Role, SetGroup};

use crate::auth::{MAX_PASSWORD, MIN_PASSWORD, hash_password};

const USAGE: &str = "Use: staff add <username> <display name> [--if-missing] | staff password <username> | staff lock <username> | staff unlock <username> | staff role <username> director|agent | staff list";

pub async fn run(cfg: &AppConfig, args: &[String]) -> Result<()> {
    let pool = database::connect(cfg).await?;
    let arg = |i: usize| args.get(i).map(String::as_str);
    match (arg(0), arg(1)) {
        (Some("add"), Some(username)) => {
            let username = clean_username(username)?;
            let Some(display_name) = arg(2)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 100)
            else {
                bail!("a display name of 1 to 100 characters is needed. {USAGE}");
            };
            let if_missing = args.iter().any(|a| a == "--if-missing");
            let hash = hash_password(&read_password()?)?;
            match staff::add(
                &pool,
                &username,
                display_name,
                &hash,
                GroupRef::BuiltIn(Role::Agent),
            )
            .await?
            {
                AddStaff::Added(id) => println!("added {username} (id {id})"),
                AddStaff::UsernameTaken if if_missing => {
                    println!("{username} is already there, left as it is")
                }
                AddStaff::UsernameTaken => bail!("{username} is already there"),
                AddStaff::NoGroup => bail!("the built-in group is missing: run the migrations"),
            }
        }
        (Some("password"), Some(username)) => {
            let username = clean_username(username)?;
            let hash = hash_password(&read_password()?)?;
            if !staff::set_password(&pool, &username, &hash).await? {
                bail!("no account {username}");
            }
            println!("password of {username} changed; signed out everywhere");
        }
        (Some(action @ ("lock" | "unlock")), Some(username)) => {
            let username = clean_username(username)?;
            if staff::set_locked(&pool, &username, action == "lock")
                .await?
                .is_none()
            {
                bail!("no account {username}");
            }
            println!("{username} {action}ed");
        }
        (Some("role"), Some(username)) => {
            let username = clean_username(username)?;
            let Some(role) = arg(2).and_then(Role::parse) else {
                bail!("director or agent. {USAGE}")
            };
            match staff::set_group(&pool, &username, GroupRef::BuiltIn(role)).await? {
                SetGroup::Done => {}
                SetGroup::NoAccount => bail!("no account {username}"),
                SetGroup::NoGroup => bail!("the built-in group is missing: run the migrations"),
            }
            println!("{username} is now {}", role.as_str());
        }
        (Some("list"), None) => {
            for s in staff::list(&pool).await? {
                let seen = s
                    .last_seen_at
                    .map_or("never".to_string(), |t| t.to_rfc3339());
                println!(
                    "{}\t{}\t{}\t{}\tlast seen {seen}",
                    s.username,
                    s.display_name,
                    s.group_name,
                    if s.locked { "LOCKED" } else { "active" }
                );
            }
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

/// Lowercase letters, digits, dot, dash and underscore, 3 to 50 (the database checks the same).
pub fn clean_username(raw: &str) -> Result<String> {
    let u = raw.trim().to_lowercase();
    let ok = (3..=50).contains(&u.len())
        && u.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || ".-_".contains(c));
    if !ok {
        bail!("username '{raw}': 3 to 50 of a-z, 0-9, '.', '-', '_'");
    }
    Ok(u)
}

fn read_password() -> Result<String> {
    let password = match std::env::var("MTM_STAFF_PASSWORD") {
        Ok(p) => p,
        Err(_) => {
            eprintln!("password (one line):");
            let mut line = String::new();
            std::io::stdin()
                .read_line(&mut line)
                .context("cannot read the password")?;
            line.trim_end_matches(['\r', '\n']).to_string()
        }
    };
    let n = password.chars().count();
    if !(MIN_PASSWORD..=MAX_PASSWORD).contains(&n) {
        bail!("the password must have {MIN_PASSWORD} to {MAX_PASSWORD} characters");
    }
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::clean_username;

    #[test]
    fn usernames() {
        assert_eq!(clean_username(" Thu.Ha ").unwrap(), "thu.ha");
        assert_eq!(clean_username("nv_01-a").unwrap(), "nv_01-a");
        for bad in ["ab", "thu ha", "hà", "a@b", &"x".repeat(51)] {
            assert!(clean_username(bad).is_err(), "{bad}");
        }
    }
}
