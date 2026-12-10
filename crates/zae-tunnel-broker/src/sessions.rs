//! Starting, resuming and ending sessions, and their records.

use std::time::Duration;

use aws_sdk_ssm::{
    config::{Config, retry::RetryConfig, timeout::TimeoutConfig},
    error::{DisplayErrorContext, ProvideErrorMetadata, SdkError},
    operation::{
        resume_session::ResumeSessionOutput,
        start_session::{StartSessionError, StartSessionOutput},
    },
    types::{SessionFilter, SessionFilterKey, SessionState},
};
use aws_smithy_async::time::SharedTimeSource;
use aws_types::SdkConfig;
use tokio::{task::JoinSet, time::timeout};
use uuid::Uuid;
use zae_tunnel_grant::Grant;
use zae_tunnel_types::{
    CountedSession, Kept, Owner, Protocol, ResumedSession, ServiceName, SessionCounts, SessionId,
    SessionRecord, SessionRequest, StartedSession, TunnelId, TunnelRecord,
};

use crate::{
    Settings,
    answer::{Cap, Offline, Refusal},
    aws::{self, OPERATION, failed, text},
    counts::{self, Counts, Room},
    grant_keys::GrantKeys,
};

/// How long the table keeps the record of a start whose outcome nobody knows. A session
/// that AWS started and no client opened ends by itself well before.
const KEPT_UNKNOWN: Duration = Duration::from_hours(24);

/// How long a start waits before each time it is made again, when AWS answers that it
/// starts no more for now: it starts 3 a second in an account and region. With these the
/// longest run of calls to AWS that a start makes stays within what the broker has.
const THROTTLED: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
];

/// How long a start may be under way, longer than any call to the broker takes. After it a
/// session that no client was given holds no place.
const UNDER_WAY: u64 = 60;

/// How long a client is asked to wait when it has as many live sessions as it may. A place
/// is free once its session ends, which the broker may learn only from AWS.
const LIVE_WAIT: u64 = 60;

/// The most protocols that a client or an agent offers, and the longest name of one.
const MOST_PROTOCOLS: usize = 16;
const LONGEST_PROTOCOL: usize = 255;

/// More than what the broker calls any session. The table refuses what is too long for
/// a key.
const LONGEST_ID: usize = 255;

/// The sessions of a deployment.
#[derive(Debug)]
pub(crate) struct Sessions {
    settings: Settings,
    clock: SharedTimeSource,
    dynamodb: aws_sdk_dynamodb::Client,
    ssm: aws_sdk_ssm::Client,
    counts: Counts,
}

/// Why AWS gave no session.
enum NotStarted {
    /// AWS started none.
    Refused(Refusal),
    /// AWS may have started one.
    Unknown(Refusal),
}

impl Sessions {
    pub(crate) fn new(config: &SdkConfig, settings: Settings) -> Sessions {
        let dynamodb = aws_sdk_dynamodb::Client::new(config);
        Sessions {
            counts: Counts::new(settings.table.clone(), dynamodb.clone()),
            settings,
            clock: config.time_source().unwrap_or_default(),
            dynamodb,
            ssm: aws_sdk_ssm::Client::new(config),
        }
    }

    /// Starts a session to the owner's tunnel, with a grant for one of its services.
    ///
    /// Its record is written and its grant signed before AWS is asked for it, since each
    /// session that starts is paid for. One that starts and is then given to nobody is
    /// terminated.
    pub(crate) async fn start(
        &self,
        owner: &Owner,
        tunnel: TunnelRecord,
        request: SessionRequest,
        grant_keys: &GrantKeys,
    ) -> Result<StartedSession, Refusal> {
        let (Some(tunnel_key), Some(node)) = (tunnel.public_key, tunnel.node_id()) else {
            return Err(Refusal::TunnelOffline(tunnel.name, Offline::NeverReported));
        };
        if !tunnel.has(&request.target.service) {
            return Err(Refusal::NoSuchService);
        }
        // The device says what is best.
        let mut spoken = tunnel.protocols.iter();
        let protocol = spoken.find(|protocol| request.protocols.contains(protocol));
        let Some(protocol) = protocol else {
            return Err(Refusal::ProtocolUnsupported(tunnel.name));
        };
        let now = aws::now(&self.clock);
        let id = SessionId::new(Uuid::new_v4());
        let record = SessionRecord {
            key: SessionRecord::key(owner, &id),
            id,
            tunnel: tunnel.id.clone(),
            name: tunnel.name.clone(),
            node: node.to_owned(),
            client_key: request.client_key,
            protocol: protocol.clone(),
            started: now.as_secs(),
            kept: Kept::Until((now + KEPT_UNKNOWN).as_secs()),
        };
        let grant = Grant {
            tunnel: tunnel.id.to_string(),
            service: request.target.service.into(),
            owner: owner.to_string(),
            client_key: request.client_key,
            protocol: protocol.clone(),
            expires: (now + self.settings.grant_life).as_secs(),
        };
        let (grant, written, counted) = tokio::join!(
            grant_keys.sign(&grant),
            self.write(&record),
            self.count(owner, &record),
        );
        let grant = match counted.and(written).and(grant) {
            Ok(grant) => grant,
            Err(refusal) => {
                // It may have been written and counted all the same.
                self.give_back(&record).await;
                return Err(refusal);
            }
        };
        let session = match self.open(&record).await {
            Ok(session) => session,
            Err(NotStarted::Refused(refusal)) => {
                self.give_back(&record).await;
                return Err(refusal);
            }
            // The record stays, and says that there may be one.
            Err(NotStarted::Unknown(refusal)) => return Err(refusal),
        };
        let (aws_id, stream_url, token) = session;
        if let Err(refusal) = self.complete(&record, &aws_id).await {
            self.abandon(&record, aws_id).await;
            return Err(refusal);
        }
        Ok(StartedSession {
            session: record.id,
            stream_url,
            token,
            grant,
            tunnel_key,
        })
    }

    /// The owner's session of this id, if AWS is known to have started it. Nothing but what
    /// is the owner's is read.
    pub(crate) async fn known(
        &self,
        owner: &Owner,
        id: &SessionId,
    ) -> Result<Option<SessionRecord>, Refusal> {
        if id.as_str().len() > LONGEST_ID {
            return Ok(None);
        }
        let key = SessionRecord::key(owner, id);
        let read = self
            .dynamodb
            .query()
            .table_name(&self.settings.table)
            .key_condition_expression("pk = :owner AND sk = :session")
            .expression_attribute_values(":owner", text(key.pk))
            .expression_attribute_values(":session", text(key.sk))
            // So that a session just started, and one just ended, is seen.
            .consistent_read(true)
            .send()
            .await
            .map_err(failed("Query"))?;
        let item = read.items.unwrap_or_default().into_iter().next();
        let record = item.map(serde_dynamo::from_item::<_, SessionRecord>);
        let record = record.transpose().map_err(failed("a record"))?;
        Ok(record.filter(|record| record.aws_id().is_some()))
    }

    /// A grant for a service of a session's tunnel, for the client that has the session.
    pub(crate) async fn grant(
        &self,
        owner: &Owner,
        session: SessionRecord,
        service: ServiceName,
        grant_keys: &GrantKeys,
    ) -> Result<String, Refusal> {
        let expires = aws::now(&self.clock) + self.settings.grant_life;
        let grant = Grant {
            tunnel: session.tunnel.to_string(),
            service: service.into(),
            owner: owner.to_string(),
            client_key: session.client_key,
            protocol: session.protocol,
            expires: expires.as_secs(),
        };
        grant_keys.sign(&grant).await
    }

    /// What opens a session's stream again. AWS gives it as often as it is asked, and starts
    /// nothing.
    pub(crate) async fn resume(&self, session: &SessionRecord) -> Result<ResumedSession, Refusal> {
        let id = session.aws_id().ok_or(Refusal::NoSuchSession)?;
        let resumed = self.ssm.resume_session().session_id(id).send().await;
        match resumed {
            Ok(ResumeSessionOutput {
                stream_url: Some(stream_url),
                token_value: Some(token),
                ..
            }) if !token.is_empty() => Ok(ResumedSession { stream_url, token }),
            Err(error) if !is_over(&error) => Err(failed("ResumeSession")(error)),
            // It ended: AWS answers so for a session that ended, with an error `is_over`
            // takes as such or, for one that stays `Terminating`, with an empty token
            // (`docs/research/2026-12-04-aws-session-behaviour.md`). Were it there all the
            // same, whoever is told that it is not would leave it there.
            _ => {
                let _ = self.terminate(session).await;
                Err(Refusal::NoSuchSession)
            }
        }
    }

    /// Ends a session, whether or not it had ended, and removes its record.
    pub(crate) async fn terminate(&self, session: &SessionRecord) -> Result<(), Refusal> {
        let id = session.aws_id().ok_or(Refusal::NoSuchSession)?;
        let ended = self.ssm.terminate_session().session_id(id).send().await;
        if let Err(error) = ended
            && !is_over(&error)
        {
            return Err(failed("TerminateSession")(error));
        }
        self.forget(session).await;
        Ok(())
    }

    /// Counts a start of the owner's, and of the deployment's, and gives its session a place
    /// among the owner's live ones, if each cap allows it. What a cap refuses may be counted
    /// by the others all the same.
    async fn count(&self, owner: &Owner, record: &SessionRecord) -> Result<(), Refusal> {
        let session = CountedSession::of(record).to_string();
        let counted = timeout(OPERATION, async {
            let (owners, deployments) = tokio::join!(
                self.count_owners(owner, &session),
                self.count_deployments(&session),
            );
            owners.and(deployments)
        });
        counted.await.unwrap_or_else(|_| {
            tracing::error!("the sessions were not counted within {OPERATION:?}");
            Err(Refusal::Unavailable)
        })
    }

    async fn count_owners(&self, owner: &Owner, session: &str) -> Result<(), Refusal> {
        let key = SessionCounts::key(owner);
        let live = self.settings.live_limit.get();
        let starts = self.settings.start_limit.get();
        let sets = [(LIVE, live), (STARTS, starts)];
        while let Some(full) = self.counts.add(key.clone(), &sets, session).await? {
            let now = self.now().as_secs();
            match counts::room(&full[STARTS], starts, now) {
                Room::Made(out) => self.counts.remove(key.clone(), &[STARTS], out).await?,
                Room::After(wait) => {
                    let cap = Cap::Starts(starts);
                    return Err(Refusal::CapReached { cap, wait });
                }
                Room::Left if full[LIVE].len() >= live as usize => {
                    let over = self.over(owner, &full[LIVE]).await?;
                    if over.is_empty() {
                        let cap = Cap::Live(live);
                        let wait = LIVE_WAIT;
                        return Err(Refusal::CapReached { cap, wait });
                    }
                    self.counts.remove(key.clone(), &[LIVE], over).await?;
                }
                // Another call has made room since.
                Room::Left => {}
            }
        }
        Ok(())
    }

    async fn count_deployments(&self, session: &str) -> Result<(), Refusal> {
        let key = SessionCounts::deployment();
        let starts = self.settings.deployment_start_limit.get();
        let sets = [(STARTS, starts)];
        while let Some(full) = self.counts.add(key.clone(), &sets, session).await? {
            let now = self.now().as_secs();
            match counts::room(&full[STARTS], starts, now) {
                Room::Made(out) => self.counts.remove(key.clone(), &[STARTS], out).await?,
                Room::After(wait) => {
                    let cap = Cap::DeploymentStarts(starts);
                    return Err(Refusal::CapReached { cap, wait });
                }
                Room::Left => {}
            }
        }
        Ok(())
    }

    /// Those of an owner's places whose sessions are over, and whose records are removed.
    /// A session is over when AWS lists it among those that ended, and when no client was
    /// given it once its start can be under way no more. The broker is not told when a
    /// session ends otherwise, as when its agent ends one whose client it has not heard for
    /// its `away` and tells AWS; AWS's idle timeout ends none
    /// (`docs/research/2026-12-04-aws-session-behaviour.md`, facts 1 and 8).
    async fn over(&self, owner: &Owner, live: &[String]) -> Result<Vec<String>, Refusal> {
        let records = self.records(owner).await?;
        let now = self.now().as_secs();
        let mut over = Vec::new();
        let mut asked = JoinSet::new();
        for member in live {
            let Some(counted) = CountedSession::read(member) else {
                over.push(member.clone());
                continue;
            };
            let record = records.iter().find(|record| record.id == counted.session);
            match record.and_then(|record| Some((record, record.aws_id()?))) {
                Some((record, aws_id)) => {
                    let ended = has_ended(self.ssm.clone(), aws_id.to_owned());
                    let record = record.clone();
                    asked.spawn(async move { ended.await.then_some(record) });
                }
                None if counted.started + UNDER_WAY <= now => over.push(member.clone()),
                None => {}
            }
        }
        for record in asked.join_all().await.into_iter().flatten() {
            self.forget(&record).await;
            over.push(CountedSession::of(&record).to_string());
        }
        Ok(over)
    }

    /// Ends every session to a tunnel that a client was given, of the owner whose items are
    /// under `partition`, and removes their records.
    pub(crate) async fn end_all(&self, partition: &str, tunnel: &TunnelId) -> Result<(), Refusal> {
        let mut ended = Ok(());
        for record in self.records_under(partition).await? {
            if record.tunnel == *tunnel && record.aws_id().is_some() {
                ended = ended.and(self.terminate(&record).await);
            }
        }
        ended
    }

    /// An owner's records of sessions.
    async fn records(&self, owner: &Owner) -> Result<Vec<SessionRecord>, Refusal> {
        self.records_under(&TunnelRecord::partition(owner)).await
    }

    async fn records_under(&self, partition: &str) -> Result<Vec<SessionRecord>, Refusal> {
        let items: Result<Vec<_>, _> = self
            .dynamodb
            .query()
            .table_name(&self.settings.table)
            .key_condition_expression("pk = :owner AND begins_with(sk, :sessions)")
            .expression_attribute_values(":owner", text(partition))
            .expression_attribute_values(":sessions", text(SessionRecord::PREFIX))
            // So that a session just started is seen.
            .consistent_read(true)
            .into_paginator()
            .items()
            .send()
            .collect()
            .await;
        let records = serde_dynamo::from_items(items.map_err(failed("Query"))?);
        records.map_err(failed("a record"))
    }

    /// Counts no more a session that AWS was not asked for, or did not start, and removes
    /// its record. When that fails, its start counts for a day, and its place goes when the
    /// owner's are all taken, a minute after the start.
    async fn give_back(&self, record: &SessionRecord) {
        let session = vec![CountedSession::of(record).to_string()];
        let deployments = SessionCounts::deployment();
        // Why each fails is logged, and the caller has an answer already.
        let (_, _) = tokio::join!(
            self.forget_counted(record, &[LIVE, STARTS]),
            self.counts.remove(deployments, &[STARTS], session),
        );
    }

    fn now(&self) -> Duration {
        aws::now(&self.clock)
    }

    async fn write(&self, record: &SessionRecord) -> Result<(), Refusal> {
        let item = serde_dynamo::to_item(record).map_err(failed("a record"))?;
        self.dynamodb
            .put_item()
            .table_name(&self.settings.table)
            .set_item(Some(item))
            .send()
            .await
            .map_err(failed("PutItem"))?;
        Ok(())
    }

    /// Asks AWS for the session, and returns its id, its stream's address and the token.
    /// It asks once: were it to ask again because an answer was lost, AWS would start
    /// another. Only when AWS answers that it starts no more for now, and so started none,
    /// does it ask again, a few times.
    async fn open(&self, record: &SessionRecord) -> Result<(String, String, String), NotStarted> {
        let once = TimeoutConfig::builder().operation_attempt_timeout(OPERATION);
        let once = Config::builder()
            .retry_config(RetryConfig::disabled())
            .timeout_config(once.operation_timeout(OPERATION).build());
        let mut waits = THROTTLED.into_iter();
        let started = loop {
            let started = self
                .ssm
                .start_session()
                .target(&record.node)
                .document_name(&self.settings.document)
                .reason(record.id.as_str())
                .customize()
                .config_override(once.clone())
                .send()
                .await;
            match started {
                Err(error) if is_throttled(&error) => match waits.next() {
                    Some(wait) => tokio::time::sleep(wait).await,
                    None => {
                        tracing::warn!("StartSession: {}", DisplayErrorContext(error));
                        return Err(NotStarted::Refused(Refusal::Busy));
                    }
                },
                started => break started,
            }
        };
        match started {
            Ok(StartSessionOutput {
                session_id: Some(id),
                stream_url: Some(url),
                token_value: Some(token),
                ..
            }) => Ok((id, url, token)),
            Ok(StartSessionOutput { session_id, .. }) => {
                tracing::error!("StartSession answered no session, or no way to open it");
                if let Some(id) = session_id {
                    self.abandon(record, id).await;
                }
                Err(NotStarted::Unknown(Refusal::Unavailable))
            }
            Err(error) => Err(self.not_started(record, error)),
        }
    }

    fn not_started(
        &self,
        record: &SessionRecord,
        error: SdkError<StartSessionError>,
    ) -> NotStarted {
        // AWS's own word that the agent holds no channel to it. It starts no session then,
        // and there is none to pay for.
        if error.as_service_error().is_some_and(is_offline) {
            let name = record.name.clone();
            return NotStarted::Refused(Refusal::TunnelOffline(name, Offline::NotConnected));
        }
        let refused = match &error {
            SdkError::ServiceError(answer) => answer.raw().status().is_client_error(),
            SdkError::ConstructionFailure(_) => true,
            _ => false,
        };
        let refusal = failed("StartSession")(error);
        match refused {
            true => NotStarted::Refused(refusal),
            false => NotStarted::Unknown(refusal),
        }
    }

    /// Adds to a session's record what AWS calls it, which keeps the record.
    async fn complete(&self, record: &SessionRecord, aws_id: &str) -> Result<(), Refusal> {
        self.dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(&record.key.pk))
            .key("sk", text(&record.key.sk))
            .update_expression("SET kept = :session")
            .condition_expression("attribute_exists(pk)")
            .expression_attribute_values(":session", text(aws_id))
            .send()
            .await
            .map_err(failed("UpdateItem"))?;
        Ok(())
    }

    /// Ends a session that is given to nobody. When that fails, its record stays.
    async fn abandon(&self, record: &SessionRecord, aws_id: String) {
        let ended = self.ssm.terminate_session().session_id(aws_id).send().await;
        match ended {
            Ok(_) => self.forget(record).await,
            Err(error) => tracing::error!("TerminateSession: {}", DisplayErrorContext(error)),
        }
    }

    /// Removes the record of a session that is not there, and then its place among its
    /// owner's live ones. When that fails, the record goes by itself if it never had AWS's
    /// id, and the place goes when the owner's are all taken, as its record is gone.
    async fn forget(&self, record: &SessionRecord) {
        let _ = self.forget_counted(record, &[LIVE]).await;
    }

    /// The same, and it removes the session from these sets of its owner's.
    async fn forget_counted(&self, record: &SessionRecord, sets: &[&str]) -> Result<(), Refusal> {
        let deleted = self
            .dynamodb
            .delete_item()
            .table_name(&self.settings.table)
            .key("pk", text(&record.key.pk))
            .key("sk", text(&record.key.sk));
        if let Err(error) = deleted.send().await {
            tracing::warn!("DeleteItem: {}", DisplayErrorContext(error));
        }
        let session = vec![CountedSession::of(record).to_string()];
        self.counts
            .remove(SessionCounts::of(record), sets, session)
            .await
    }
}

/// The set of an owner's sessions that hold a place.
const LIVE: &str = "live";
/// The set of sessions started in the last day.
const STARTS: &str = "starts";

/// Whether AWS lists a session, by its own id, among those that ended. When it cannot be
/// asked, the session is taken to go on. What AWS lists, measured, is in
/// `docs/research/2026-12-04-aws-session-behaviour.md`.
async fn has_ended(ssm: aws_sdk_ssm::Client, aws_id: String) -> bool {
    let filter = SessionFilter::builder()
        .key(SessionFilterKey::SessionId)
        .value(&aws_id)
        .build();
    let Ok(filter) = filter else {
        return false;
    };
    let ended = ssm
        .describe_sessions()
        .state(SessionState::History)
        .filters(filter)
        .send()
        .await;
    match ended {
        Ok(ended) => ended
            .sessions()
            .iter()
            .any(|session| session.session_id() == Some(&aws_id)),
        Err(error) => {
            tracing::warn!("DescribeSessions: {}", DisplayErrorContext(error));
            false
        }
    }
}

/// Whether AWS refuses to act on a session, which has AWS's own id, because it ended.
/// Beside what its reference names there is what it says of a session whose state is not
/// the one that the call is for. What AWS answers, measured, is in
/// `docs/research/2026-12-04-aws-session-behaviour.md`.
fn is_over<E: ProvideErrorMetadata>(error: &SdkError<E>) -> bool {
    let code = error.as_service_error().and_then(|error| error.code());
    matches!(code, Some("DoesNotExistException" | "ValidationException"))
}

/// Whether AWS answers that it was asked too often, by the codes that the SDK itself
/// retries for. It started nothing then.
fn is_throttled<E: ProvideErrorMetadata>(error: &SdkError<E>) -> bool {
    let code = error.as_service_error().and_then(|error| error.code());
    matches!(code, Some("ThrottlingException" | "Throttling"))
}

fn is_offline(error: &StartSessionError) -> bool {
    error.is_target_not_connected()
}

/// Refuses what no client or agent of ours offers.
pub(crate) fn offered(protocols: &[Protocol]) -> Result<(), Refusal> {
    let invalid = |why: String| Err(Refusal::InvalidRequest(why));
    if !(1..=MOST_PROTOCOLS).contains(&protocols.len()) {
        return invalid(format!(
            "`protocols` takes from 1 to {MOST_PROTOCOLS} names"
        ));
    }
    let named = |protocol: &Protocol| match protocol {
        Protocol::Unknown(name) => {
            let length = 1..=LONGEST_PROTOCOL;
            length.contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_graphic())
        }
        Protocol::NoiseIk | Protocol::NoiseIkHfs => true,
    };
    if !protocols.iter().all(named) {
        return invalid(format!(
            "a name in `protocols` is up to {LONGEST_PROTOCOL} printable ASCII characters with \
             no space"
        ));
    }
    Ok(())
}
