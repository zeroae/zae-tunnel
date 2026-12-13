//! Whether a person is admitted to a broker, by its policy: one organisation and its
//! teams, or the whole organisation where the policy says so (spec #360, decision 19).
//! Asked of GitHub at sign-in, when the code is exchanged and before every renewal.
//!
//! A policy names an organisation and its teams, and GitHub is asked by their ids (spec
//! #360, decision 20). The first time a name resolves, the issuer keeps the id it
//! resolved to in its table, and asks by that id from then on: a team renamed keeps its
//! members, and a deleted team's name, taken by another team, admits nobody new. Nothing
//! is kept of a name that resolves to nothing, which is looked up again the next time. The
//! crate's README says how an operator points a policy at another team of the same name.

use oauth_as::store::StorageError;

use crate::{
    Issuer, Teams,
    github::{Failed, GitHub, TeamIds},
};

fn unread(error: StorageError) -> Failed {
    Failed::Unreachable(format!("the table: {error}"))
}

impl Issuer {
    /// The login of the person `subject` names where they are admitted, now, to the broker
    /// a grant is for, or why not: what a grant holds of them is their GitHub id.
    pub(crate) async fn admitted_now(
        &self,
        subject: &str,
        resource: &[String],
    ) -> Result<Result<String, String>, Failed> {
        let Some(id) = subject
            .strip_prefix("github:")
            .and_then(|id| id.parse().ok())
        else {
            return Ok(Err("the subject is no GitHub account".into()));
        };
        let [resource] = resource else {
            return Ok(Err("the sign-in is for more than one broker".into()));
        };
        // A broker the issuer no longer has a policy for is refused before GitHub is asked.
        if self.admission(resource).is_none() {
            return Ok(Err("the broker has no policy".into()));
        }
        let Some(github) = self.github.as_ref() else {
            return Ok(Err("the issuer has no GitHub App".into()));
        };
        // GitHub asks membership by login, and a login can change.
        let Some(login) = github.login(id).await? else {
            return Ok(Err("GitHub has no such account".into()));
        };
        match self.admits(github, resource, &login).await? {
            Ok(()) => Ok(Ok(login)),
            Err(why) => Ok(Err(format!("{login}: {why}"))),
        }
    }

    /// `Ok(())` where the person `login` is admitted to the broker that has the address
    /// `resource`, or why not. A team its policy names and GitHub does not have admits
    /// nobody through it, and a member of another team the policy lists is still
    /// admitted; an organisation GitHub does not have refuses everyone. Either is logged
    /// as an error, since only the operator can put it right.
    pub(crate) async fn admits(
        &self,
        github: &GitHub,
        resource: &str,
        login: &str,
    ) -> Result<Result<(), String>, Failed> {
        let Some(admission) = self.admission(resource) else {
            return Ok(Err("the broker has no policy".into()));
        };
        let missing = |missing: &str| {
            let why = "the broker's policy names what GitHub does not have";
            tracing::error!(resource, missing, "{why}");
        };
        let name = &admission.organization;
        let Some(organization) = self.organization(github, name).await? else {
            missing(&format!("the organisation {name}"));
            return Ok(Err(format!("the organisation {name} is missing")));
        };
        let teams = match &admission.teams {
            Teams::Of(teams) => teams,
            Teams::WholeOrganization => {
                return match github.in_organization(organization, login).await? {
                    true => Ok(Ok(())),
                    false => Ok(Err(format!("no member of {name} ({organization})"))),
                };
            }
        };
        if teams.is_empty() {
            return Ok(Err("the broker's policy names no team".into()));
        }
        let mut why = Vec::new();
        for written in teams {
            let named = format!("{name}/{}", written.name);
            let team = match written.id {
                Some(team) => TeamIds { organization, team },
                None => match self.team(github, organization, name, &written.name).await? {
                    Some(team) => team,
                    None => {
                        missing(&format!("the team {named}"));
                        why.push(format!("{named} is missing"));
                        continue;
                    }
                },
            };
            if github.member(team, login).await? {
                return Ok(Ok(()));
            }
            let id = team.team;
            match github.exists(team).await? {
                true => why.push(format!("no member of {named} (team {id})")),
                false => {
                    missing(&format!("the team {named} (team {id}), which is gone"));
                    why.push(format!("{named} (team {id}) is gone"));
                }
            }
        }
        Ok(Err(why.join("; ")))
    }

    /// The id of the organisation `name`: the one kept, or the one it resolves to now.
    async fn organization(&self, github: &GitHub, name: &str) -> Result<Option<u64>, Failed> {
        let pin = format!("organization {}", name.to_lowercase());
        if let Some(id) = self.store.pinned(&pin).await.map_err(unread)? {
            return Ok(Some(id));
        }
        let Some(id) = github.organization(name).await? else {
            return Ok(None);
        };
        tracing::info!(organization = name, id, "resolved an organisation");
        Ok(Some(self.store.pin(&pin, id).await.map_err(unread)?))
    }

    /// The team `name` of the organisation `organization`, whose login is `login`: the
    /// one kept, or the one it resolves to now. A team of that name in another
    /// organisation is not it.
    async fn team(
        &self,
        github: &GitHub,
        organization: u64,
        login: &str,
        name: &str,
    ) -> Result<Option<TeamIds>, Failed> {
        let pin = format!("team {organization} {}", name.to_lowercase());
        if let Some(team) = self.store.pinned(&pin).await.map_err(unread)? {
            return Ok(Some(team));
        }
        let found = github.team(login, name).await?;
        let Some(team) = found.filter(|found| found.organization == organization) else {
            return Ok(None);
        };
        let named = format!("{login}/{name}");
        tracing::info!(team = named, id = team.team, "resolved a team");
        Ok(Some(self.store.pin(&pin, team).await.map_err(unread)?))
    }
}
