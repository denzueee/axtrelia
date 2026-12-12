#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Against a real PostgreSQL with the restricted application role.

use authz::EnvironmentKind;
use connections::{Actor as ConnectionActor, ConnectionError, NewConnection};
use devices::{
    Actor, DeviceError, NewDataPoint, PointChange, create_asset, create_point, delete_asset,
    delete_point, get_asset, get_point, list_assets, list_points, points_using, update_asset,
    update_point,
};
use secrets::Keyring;
use serde_json::{Value, json};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{AssetId, ConnectionId, EnvironmentId, OrganizationId, TenantContext, UserId};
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

    async fn asset(&self, db: &TestDb, environment: EnvironmentId, name: &str) -> AssetId {
        let mut tx = self.tx(db).await;
        let id = create_asset(&mut tx, self.id, environment, name, "", self.actor())
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }

    async fn connection(
        &self,
        db: &TestDb,
        environment: EnvironmentId,
        name: &str,
    ) -> ConnectionId {
        let ring = Keyring::parse(&Keyring::generate_line("test").unwrap()).unwrap();
        let mut tx = self.tx(db).await;
        let id = connections::create(
            &mut tx,
            &ring,
            self.id,
            NewConnection {
                environment,
                connector_id: "modbus-tcp",
                connector_version: "0.1.0",
                name,
                config: &json!({ "host": "10.0.0.5" }),
                writes: false,
                credentials: &[],
            },
            ConnectionActor {
                user: self.user,
                request_id: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }
}

fn read() -> Value {
    json!({ "table": "holding", "address": 100, "count": 2, "data_type": "f32" })
}

async fn point(
    db: &TestDb,
    org: &Org,
    environment: EnvironmentId,
    asset: AssetId,
    connection: ConnectionId,
    name: &str,
) -> Result<shared_kernel::DataPointId, DeviceError> {
    let mut tx = org.tx(db).await;
    let input = read();
    let result = create_point(
        &mut tx,
        org.id,
        NewDataPoint {
            environment,
            asset,
            connection,
            name,
            unit: "degC",
            operation: "read_registers",
            input: &input,
            value_path: "/values/0",
        },
        org.actor(),
    )
    .await;
    if result.is_ok() {
        tx.commit().await.unwrap();
    }
    result
}

#[tokio::test]
async fn an_asset_is_created_read_changed_and_removed() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = org.asset(&db, org.staging, "Chiller 1").await;

    let mut tx = org.tx(&db).await;
    let asset = get_asset(&mut tx, org.id, org.staging, id).await.unwrap();
    assert_eq!(
        (asset.name.as_str(), asset.description.as_str()),
        ("Chiller 1", "")
    );
    update_asset(
        &mut tx,
        org.id,
        org.staging,
        id,
        Some("Chiller 2"),
        Some("Roof, north"),
        org.actor(),
    )
    .await
    .unwrap();
    let asset = get_asset(&mut tx, org.id, org.staging, id).await.unwrap();
    assert_eq!(asset.name, "Chiller 2");
    assert_eq!(asset.description, "Roof, north");
    // Nothing to change keeps what is stored.
    update_asset(&mut tx, org.id, org.staging, id, None, None, org.actor())
        .await
        .unwrap();
    assert_eq!(
        get_asset(&mut tx, org.id, org.staging, id).await.unwrap(),
        asset
    );
    delete_asset(&mut tx, org.id, org.staging, id, org.actor())
        .await
        .unwrap();
    assert!(matches!(
        get_asset(&mut tx, org.id, org.staging, id).await,
        Err(DeviceError::NotFound)
    ));
    assert!(
        list_assets(&mut tx, org.id, org.staging)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn names_are_unique_per_environment_not_across_them() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    org.asset(&db, org.staging, "Chiller").await;
    // Production has its own registry.
    org.asset(&db, org.production, "Chiller").await;

    let mut tx = org.tx(&db).await;
    let twice = create_asset(&mut tx, org.id, org.staging, "Chiller", "", org.actor()).await;
    assert!(matches!(twice, Err(DeviceError::Conflict)));
}

#[tokio::test]
async fn an_asset_is_only_reached_through_its_own_environment() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = org.asset(&db, org.production, "Boiler").await;

    let mut tx = org.tx(&db).await;
    assert!(matches!(
        get_asset(&mut tx, org.id, org.staging, id).await,
        Err(DeviceError::NotFound)
    ));
    assert!(matches!(
        update_asset(
            &mut tx,
            org.id,
            org.staging,
            id,
            Some("x"),
            None,
            org.actor()
        )
        .await,
        Err(DeviceError::NotFound)
    ));
    assert!(matches!(
        delete_asset(&mut tx, org.id, org.staging, id, org.actor()).await,
        Err(DeviceError::NotFound)
    ));
    assert!(
        list_assets(&mut tx, org.id, org.staging)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        list_assets(&mut tx, org.id, org.production)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn n_another_organization_sees_and_changes_nothing() {
    let db = TestDb::start().await;
    let a = Org::new(&db, "ada").await;
    let b = Org::new(&db, "bob").await;
    let asset = a.asset(&db, a.staging, "Chiller").await;
    let connection = a.connection(&db, a.staging, "plc").await;
    let id = point(&db, &a, a.staging, asset, connection, "Supply")
        .await
        .unwrap();

    let mut tx = b.tx(&db).await;
    // Asked with the right ids but from the wrong organization.
    assert!(matches!(
        get_asset(&mut tx, b.id, a.staging, asset).await,
        Err(DeviceError::NotFound)
    ));
    assert!(matches!(
        get_point(&mut tx, b.id, a.staging, id).await,
        Err(DeviceError::NotFound)
    ));
    // Naming the other organization is no better: the row-level policy hides it.
    assert!(matches!(
        get_asset(&mut tx, a.id, a.staging, asset).await,
        Err(DeviceError::NotFound)
    ));
    assert!(
        list_assets(&mut tx, a.id, a.staging)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        list_points(&mut tx, a.id, a.staging, None)
            .await
            .unwrap()
            .is_empty()
    );
    // Writing into the other organization is refused by the policy.
    let attempt = create_asset(&mut tx, a.id, a.staging, "Planted", "", b.actor()).await;
    assert!(attempt.is_err());
    // Its own assets cannot be built on the other's connection.
    let own = b.asset(&db, b.staging, "Own").await;
    let result = point(&db, &b, b.staging, own, connection, "Stolen").await;
    assert!(matches!(
        result,
        Err(DeviceError::UnknownParent("connection"))
    ));
}

#[tokio::test]
async fn a_data_point_stays_inside_one_environment() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let staging_asset = org.asset(&db, org.staging, "Chiller").await;
    let production_asset = org.asset(&db, org.production, "Chiller").await;
    let staging_plc = org.connection(&db, org.staging, "plc").await;
    let production_plc = org.connection(&db, org.production, "plc").await;

    assert!(
        point(&db, &org, org.staging, staging_asset, staging_plc, "Supply")
            .await
            .is_ok()
    );
    // Staging asset with a production connection, and the other way round, in either
    // environment's name.
    for (environment, asset, connection, parent) in [
        (org.staging, staging_asset, production_plc, "connection"),
        (org.production, production_asset, staging_plc, "connection"),
        (org.staging, production_asset, staging_plc, "asset"),
        (org.production, staging_asset, production_plc, "asset"),
    ] {
        let result = point(&db, &org, environment, asset, connection, "Mixed").await;
        assert!(
            matches!(result, Err(DeviceError::UnknownParent(found)) if found == parent),
            "{result:?}"
        );
    }
    // A point is listed, and only in its own environment.
    let mut tx = org.tx(&db).await;
    assert_eq!(
        list_points(&mut tx, org.id, org.staging, None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        list_points(&mut tx, org.id, org.production, None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn data_points_are_read_changed_and_removed() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let chiller = org.asset(&db, org.staging, "Chiller").await;
    let boiler = org.asset(&db, org.staging, "Boiler").await;
    let plc = org.connection(&db, org.staging, "plc").await;
    let supply = point(&db, &org, org.staging, chiller, plc, "Supply")
        .await
        .unwrap();
    point(&db, &org, org.staging, boiler, plc, "Supply")
        .await
        .unwrap();
    // The same name on the same asset is refused.
    let twice = point(&db, &org, org.staging, chiller, plc, "Supply").await;
    assert!(matches!(twice, Err(DeviceError::Conflict)));

    let mut tx = org.tx(&db).await;
    assert_eq!(
        list_points(&mut tx, org.id, org.staging, None)
            .await
            .unwrap()
            .len(),
        2
    );
    let of_chiller = list_points(&mut tx, org.id, org.staging, Some(chiller))
        .await
        .unwrap();
    assert_eq!(of_chiller.len(), 1);
    assert_eq!(of_chiller[0].input, read());
    assert_eq!(of_chiller[0].value_path, "/values/0");

    let other = json!({ "table": "input", "address": 7, "count": 1 });
    update_point(
        &mut tx,
        org.id,
        org.staging,
        supply,
        PointChange {
            name: Some("Return"),
            unit: Some("bar"),
            read: Some(("read_registers", &other)),
            value_path: Some("/raw/0"),
        },
        org.actor(),
    )
    .await
    .unwrap();
    let changed = get_point(&mut tx, org.id, org.staging, supply)
        .await
        .unwrap();
    assert_eq!(
        (
            changed.name.as_str(),
            changed.unit.as_str(),
            changed.value_path.as_str()
        ),
        ("Return", "bar", "/raw/0")
    );
    assert_eq!(changed.input, other);
    // Only what is named changes.
    update_point(
        &mut tx,
        org.id,
        org.staging,
        supply,
        PointChange {
            unit: Some("kPa"),
            ..PointChange::default()
        },
        org.actor(),
    )
    .await
    .unwrap();
    let kept = get_point(&mut tx, org.id, org.staging, supply)
        .await
        .unwrap();
    assert_eq!((kept.name.as_str(), kept.unit.as_str()), ("Return", "kPa"));
    assert_eq!(kept.input, other);

    delete_point(&mut tx, org.id, org.staging, supply, org.actor())
        .await
        .unwrap();
    assert!(matches!(
        get_point(&mut tx, org.id, org.staging, supply).await,
        Err(DeviceError::NotFound)
    ));
}

#[tokio::test]
async fn removing_an_asset_removes_its_points_and_a_used_connection_stays() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let asset = org.asset(&db, org.staging, "Chiller").await;
    let plc = org.connection(&db, org.staging, "plc").await;
    point(&db, &org, org.staging, asset, plc, "Supply")
        .await
        .unwrap();

    // The connection cannot go while a point reads through it.
    let mut tx = org.tx(&db).await;
    assert_eq!(points_using(&mut tx, org.id, plc).await.unwrap(), 1);
    let refused = connections::delete(
        &mut tx,
        org.id,
        org.staging,
        plc,
        ConnectionActor {
            user: org.user,
            request_id: None,
        },
    )
    .await;
    assert!(
        matches!(refused, Err(ConnectionError::InUse)),
        "{refused:?}"
    );
    drop(tx);

    let mut tx = org.tx(&db).await;
    delete_asset(&mut tx, org.id, org.staging, asset, org.actor())
        .await
        .unwrap();
    assert_eq!(points_using(&mut tx, org.id, plc).await.unwrap(), 0);
    connections::delete(
        &mut tx,
        org.id,
        org.staging,
        plc,
        ConnectionActor {
            user: org.user,
            request_id: None,
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn every_change_is_audited_without_the_readings_input() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let asset = org.asset(&db, org.staging, "Chiller").await;
    let plc = org.connection(&db, org.staging, "plc").await;
    let id = point(&db, &org, org.staging, asset, plc, "Supply")
        .await
        .unwrap();
    let mut tx = org.tx(&db).await;
    delete_point(&mut tx, org.id, org.staging, id, org.actor())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action LIKE 'asset.%' OR action LIKE 'data_point.%'
          ORDER BY at, action",
    )
    .fetch_all(&db.admin)
    .await
    .unwrap();
    assert_eq!(
        actions,
        ["asset.create", "data_point.create", "data_point.delete"]
    );
}

#[tokio::test]
async fn an_environment_is_removed_after_its_data_points() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let asset = org.asset(&db, org.staging, "Chiller").await;
    let plc = org.connection(&db, org.staging, "plc").await;
    point(&db, &org, org.staging, asset, plc, "Supply")
        .await
        .unwrap();
    let remove = || {
        sqlx::query("DELETE FROM environments WHERE id = $1")
            .bind(org.staging.0)
            .execute(&db.admin)
    };

    // The cascade reaches the connection while a data point still reads through it.
    assert!(remove().await.is_err());
    // With the data points gone first, the rest follows.
    sqlx::query("DELETE FROM data_points WHERE environment_id = $1")
        .bind(org.staging.0)
        .execute(&db.admin)
        .await
        .unwrap();
    remove().await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM assets WHERE organization_id = $1")
        .bind(org.id.0)
        .fetch_one(&db.admin)
        .await
        .unwrap();
    assert_eq!(left, 0);
}
