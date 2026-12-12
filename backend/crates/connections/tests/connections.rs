#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Against a real PostgreSQL with the restricted application role.

use authz::EnvironmentKind;
use connections::{
    Actor, Change, Connection, ConnectionError, Credential, NewConnection, create, delete, get,
    list, resolve, update,
};
use secrets::Keyring;
use serde_json::{Value, json};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{ConnectionId, EnvironmentId, OrganizationId, TenantContext, UserId};
use sqlx::{Postgres, Transaction};
use tenancy::{hierarchy, organizations, users};
use test_support::TestDb;

struct Org {
    ctx: RlsContext,
    id: OrganizationId,
    user: UserId,
    staging: EnvironmentId,
    production: EnvironmentId,
}

impl Org {
    async fn new(db: &TestDb, subject: &str) -> Org {
        let mut tx = begin(&db.app, &RlsContext::subject(subject)).await.unwrap();
        let user = users::find_or_create(&mut tx, subject, None).await.unwrap();
        tx.commit().await.unwrap();
        let id = OrganizationId::new();
        let ctx = RlsContext::member(
            subject.to_string(),
            user.id.0,
            TenantContext::from_authenticated(id),
        );
        let mut tx = begin(&db.app, &ctx).await.unwrap();
        organizations::create(&mut tx, id, user.id, subject, None)
            .await
            .unwrap();
        let actor = tenancy::Actor {
            user: user.id,
            request_id: None,
        };
        let workspace = hierarchy::create_workspace(&mut tx, id, "Plant", actor)
            .await
            .unwrap();
        let project = hierarchy::create_project(&mut tx, id, workspace, "Line 1", actor)
            .await
            .unwrap();
        let mut environments = Vec::new();
        for (name, kind) in [
            ("staging", EnvironmentKind::Staging),
            ("production", EnvironmentKind::Production),
        ] {
            environments.push(
                hierarchy::create_environment(&mut tx, id, project, name, kind, actor)
                    .await
                    .unwrap(),
            );
        }
        tx.commit().await.unwrap();
        Org {
            ctx,
            id,
            user: user.id,
            staging: environments[0],
            production: environments[1],
        }
    }

    fn actor(&self) -> Actor<'static> {
        Actor {
            user: self.user,
            request_id: Some("req_test"),
        }
    }

    async fn tx(&self, db: &TestDb) -> Transaction<'static, Postgres> {
        begin(&db.app, &self.ctx).await.unwrap()
    }
}

fn keyring() -> Keyring {
    Keyring::parse(&Keyring::generate_line("test").unwrap()).unwrap()
}

fn config(url: &str) -> Value {
    json!({ "base_url": url, "auth_type": "bearer" })
}

fn token(value: &str) -> Vec<Credential> {
    vec![Credential::new("token", value)]
}

async fn add(
    db: &TestDb,
    ring: &Keyring,
    org: &Org,
    environment: EnvironmentId,
    name: &str,
    secret: &str,
) -> Result<ConnectionId, ConnectionError> {
    let mut tx = org.tx(db).await;
    let id = create(
        &mut tx,
        ring,
        org.id,
        NewConnection {
            environment,
            connector_id: "rest",
            connector_version: "0.1.0",
            name,
            config: &config("https://crm.example.com"),
            writes: false,
            credentials: &token(secret),
        },
        org.actor(),
    )
    .await?;
    tx.commit().await.unwrap();
    Ok(id)
}

async fn read(db: &TestDb, org: &Org, id: ConnectionId) -> Connection {
    let mut tx = org.tx(db).await;
    get(&mut tx, org.id, org.staging, id).await.unwrap()
}

async fn open(db: &TestDb, ring: &Keyring, org: &Org, id: ConnectionId) -> Vec<(String, String)> {
    let mut tx = org.tx(db).await;
    resolve(&mut tx, ring, org.id, org.staging, id)
        .await
        .unwrap()
        .1
        .into_iter()
        .map(|c| (c.name, c.value.to_string()))
        .collect()
}

async fn change(
    db: &TestDb,
    ring: &Keyring,
    org: &Org,
    id: ConnectionId,
    change: Change<'_>,
) -> Result<(), ConnectionError> {
    let mut tx = org.tx(db).await;
    update(&mut tx, ring, org.id, org.staging, id, change, org.actor()).await?;
    tx.commit().await.unwrap();
    Ok(())
}

async fn count(db: &TestDb, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(&db.admin).await.unwrap()
}

#[tokio::test]
async fn credentials_are_encrypted_and_never_part_of_what_is_read() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let id = add(&db, &ring, &org, org.staging, "CRM", "tok-123456")
        .await
        .unwrap();

    let connection = read(&db, &org, id).await;
    assert_eq!(connection.name, "CRM");
    assert!(!connection.writes);
    assert_eq!(connection.credentials[0].name, "token");
    assert_eq!(connection.credentials[0].version, 1);
    assert!(!format!("{connection:?}").contains("tok-123456"));
    assert_eq!(
        open(&db, &ring, &org, id).await,
        [("token".into(), "tok-123456".into())]
    );

    // Not in the table in clear text, and not in the audit trail at all.
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM connection_secrets
              WHERE position('tok-123456'::bytea IN ciphertext || wrapped_key) > 0",
        )
        .await,
        0
    );
    let detail: Value =
        sqlx::query_scalar("SELECT detail FROM audit_log WHERE action = 'connection.create'")
            .fetch_one(&db.admin)
            .await
            .unwrap();
    assert_eq!(detail["credentials"], json!(["token"]));
    assert!(!detail.to_string().contains("tok-123456"));
}

#[tokio::test]
async fn a_connection_is_only_reached_through_its_own_environment() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let id = add(&db, &ring, &org, org.production, "CRM", "tok-123456")
        .await
        .unwrap();

    let mut tx = org.tx(&db).await;
    assert!(matches!(
        get(&mut tx, org.id, org.staging, id).await,
        Err(ConnectionError::NotFound)
    ));
    assert!(matches!(
        resolve(&mut tx, &ring, org.id, org.staging, id).await,
        Err(ConnectionError::NotFound)
    ));
    assert!(matches!(
        delete(&mut tx, org.id, org.staging, id, org.actor()).await,
        Err(ConnectionError::NotFound)
    ));
    assert!(list(&mut tx, org.id, org.staging).await.unwrap().is_empty());
    let renamed = update(
        &mut tx,
        &ring,
        org.id,
        org.staging,
        id,
        Change {
            name: Some("x"),
            ..Change::default()
        },
        org.actor(),
    )
    .await;
    assert!(matches!(renamed, Err(ConnectionError::NotFound)));
}

#[tokio::test]
async fn another_organization_sees_and_touches_nothing() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let other = Org::new(&db, "mallory").await;
    let id = add(&db, &ring, &org, org.staging, "CRM", "tok-123456")
        .await
        .unwrap();

    // Even naming the right organization and environment from the wrong context.
    let mut tx = other.tx(&db).await;
    assert!(matches!(
        get(&mut tx, org.id, org.staging, id).await,
        Err(ConnectionError::NotFound)
    ));
    assert!(list(&mut tx, org.id, org.staging).await.unwrap().is_empty());
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM connection_secrets")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    drop(tx);

    // A connection cannot be placed in another organization's environment.
    assert!(matches!(
        add(&db, &ring, &other, org.staging, "Mine", "tok-123456").await,
        Err(ConnectionError::NotFound)
    ));
}

#[tokio::test]
async fn new_settings_need_the_credentials_again() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let id = add(&db, &ring, &org, org.staging, "CRM", "tok-123456")
        .await
        .unwrap();
    let elsewhere = config("https://attacker.example.com");

    let refused = change(
        &db,
        &ring,
        &org,
        id,
        Change {
            config: Some(&elsewhere),
            ..Change::default()
        },
    )
    .await;
    assert!(matches!(refused, Err(ConnectionError::CredentialsRequired)));
    assert_eq!(
        read(&db, &org, id).await.config,
        config("https://crm.example.com")
    );

    // A new name, the write switch and unchanged settings keep the credentials.
    let same = config("https://crm.example.com");
    change(
        &db,
        &ring,
        &org,
        id,
        Change {
            name: Some("CRM staging"),
            config: Some(&same),
            writes: Some(true),
            credentials: None,
            connector_version: Some("0.2.0"),
        },
    )
    .await
    .unwrap();
    let connection = read(&db, &org, id).await;
    assert_eq!(connection.connector_version, "0.2.0");
    assert_eq!(
        (connection.name.as_str(), connection.writes),
        ("CRM staging", true)
    );
    assert_eq!(connection.credentials[0].version, 1);

    let replaced = vec![
        Credential::new("username", "ada"),
        Credential::new("password", "pw-123456"),
    ];
    change(
        &db,
        &ring,
        &org,
        id,
        Change {
            config: Some(&elsewhere),
            credentials: Some(&replaced),
            ..Change::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        open(&db, &ring, &org, id).await,
        [
            ("password".into(), "pw-123456".into()),
            ("username".into(), "ada".into())
        ]
    );

    let rotated = vec![
        Credential::new("username", "ada"),
        Credential::new("password", "pw-654321"),
    ];
    change(
        &db,
        &ring,
        &org,
        id,
        Change {
            credentials: Some(&rotated),
            ..Change::default()
        },
    )
    .await
    .unwrap();
    let versions: Vec<i32> = read(&db, &org, id)
        .await
        .credentials
        .iter()
        .map(|c| c.version)
        .collect();
    // Created, replaced, rotated: the third time credentials were set.
    assert_eq!(versions, [3, 3]);
}

#[tokio::test]
async fn a_secret_copied_to_another_connection_does_not_open() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let real = add(&db, &ring, &org, org.staging, "CRM", "tok-123456")
        .await
        .unwrap();
    let mine = add(&db, &ring, &org, org.staging, "Mine", "tok-000000")
        .await
        .unwrap();
    sqlx::query(
        "UPDATE connection_secrets s SET ciphertext = r.ciphertext, wrapped_key = r.wrapped_key
           FROM connection_secrets r WHERE r.connection_id = $1 AND s.connection_id = $2",
    )
    .bind(real.0)
    .bind(mine.0)
    .execute(&db.admin)
    .await
    .unwrap();

    let mut tx = org.tx(&db).await;
    assert!(matches!(
        resolve(&mut tx, &ring, org.id, org.staging, mine).await,
        Err(ConnectionError::Unreadable)
    ));
    // Nor does anything open with another key file.
    assert!(matches!(
        resolve(&mut tx, &keyring(), org.id, org.staging, real).await,
        Err(ConnectionError::Unreadable)
    ));
}

#[tokio::test]
async fn names_are_unique_per_environment_and_deleting_removes_the_secrets() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let id = add(&db, &ring, &org, org.staging, "CRM", "tok-123456")
        .await
        .unwrap();
    assert!(matches!(
        add(&db, &ring, &org, org.staging, "CRM", "tok-123456").await,
        Err(ConnectionError::Conflict)
    ));
    add(&db, &ring, &org, org.production, "CRM", "tok-123456")
        .await
        .unwrap();

    let mut tx = org.tx(&db).await;
    delete(&mut tx, org.id, org.staging, id, org.actor())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(count(&db, "SELECT count(*) FROM connections").await, 1);
    assert_eq!(
        count(&db, "SELECT count(*) FROM connection_secrets").await,
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM audit_log WHERE action = 'connection.delete'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn settings_and_credentials_cannot_change_while_they_are_in_use() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let id = add(&db, &ring, &org, org.staging, "CRM", "tok-123456")
        .await
        .unwrap();

    let mut using = org.tx(&db).await;
    let (connection, credentials) = resolve(&mut using, &ring, org.id, org.staging, id)
        .await
        .unwrap();
    assert_eq!(connection.config, config("https://crm.example.com"));
    assert_eq!(credentials[0].value.as_str(), "tok-123456");

    let elsewhere = config("https://other.example.com");
    let new_token = token("tok-999999");
    let update = change(
        &db,
        &ring,
        &org,
        id,
        Change {
            config: Some(&elsewhere),
            credentials: Some(&new_token),
            ..Change::default()
        },
    );
    tokio::pin!(update);
    let waited = tokio::time::timeout(std::time::Duration::from_millis(500), &mut update).await;
    assert!(waited.is_err(), "the change did not wait");

    drop(using);
    update.await.unwrap();
    assert_eq!(read(&db, &org, id).await.config, elsewhere);
}

#[tokio::test]
async fn a_version_is_never_used_twice_and_a_name_only_once() {
    let db = TestDb::start().await;
    let ring = keyring();
    let org = Org::new(&db, "ada").await;
    let id = add(&db, &ring, &org, org.staging, "CRM", "tok-123456")
        .await
        .unwrap();
    for credentials in [
        vec![Credential::new("password", "pw-123456")],
        token("tok-2"),
    ] {
        change(
            &db,
            &ring,
            &org,
            id,
            Change {
                credentials: Some(&credentials),
                ..Change::default()
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(read(&db, &org, id).await.credentials[0].version, 3);

    let twice = vec![Credential::new("token", "a"), Credential::new("token", "b")];
    let refused = change(
        &db,
        &ring,
        &org,
        id,
        Change {
            credentials: Some(&twice),
            ..Change::default()
        },
    )
    .await;
    assert!(matches!(refused, Err(ConnectionError::DuplicateCredential)));
}
