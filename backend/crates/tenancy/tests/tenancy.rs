#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Integration tests against a real PostgreSQL with the restricted application role, so
//! row-level security is genuinely in force. Covers negative tests N-01, N-06, N-07, N-08-like
//! cases from docs/04-tenancy-rbac.md at the persistence level.

use authz::permissions::*;
use authz::{Decision, DenyReason, EnvironmentKind, GrantScope, Request};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{OrganizationId, TenantContext, UserId};
use tenancy::administration::{self, Admin};
use tenancy::memberships::MembershipStatus;
use tenancy::memberships::RoleBinding;
use tenancy::users::User;
use tenancy::{
    Actor, TenancyError, entitlements, hierarchy, memberships, organizations, resources, users,
};
use test_support::TestDb;
use time::{Duration, OffsetDateTime};

async fn sign_in(db: &TestDb, subject: &str) -> User {
    let mut tx = begin(&db.app, &RlsContext::subject(subject)).await.unwrap();
    let user = users::find_or_create(&mut tx, subject, Some(&format!("User {subject}")))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    user
}

fn member_ctx(user: &User, org: OrganizationId) -> RlsContext {
    RlsContext::member(
        user.subject.clone(),
        user.id.0,
        TenantContext::from_authenticated(org),
    )
}

fn by(user: &User) -> Actor<'static> {
    Actor {
        user: user.id,
        request_id: Some("req_test"),
    }
}

fn binding(
    membership: shared_kernel::MembershipId,
    role_name: &str,
    scope: GrantScope,
) -> RoleBinding<'_> {
    RoleBinding {
        membership,
        role_name,
        scope,
        expires_at: None,
    }
}

async fn create_org(db: &TestDb, owner: &User, name: &str) -> OrganizationId {
    let org = OrganizationId::new();
    let mut tx = begin(&db.app, &member_ctx(owner, org)).await.unwrap();
    organizations::create(&mut tx, org, owner.id, name, Some("req_test"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    org
}

/// The server-side proof: a tenant context exists only for an active membership.
async fn prove_membership(db: &TestDb, user: &User, org: OrganizationId) -> Option<TenantContext> {
    let ctx = RlsContext::identity(user.subject.clone(), user.id.0);
    let mut tx = begin(&db.app, &ctx).await.unwrap();
    let list = memberships::for_user(&mut tx, user.id).await.unwrap();
    list.iter()
        .find(|m| m.organization_id == org && m.status == MembershipStatus::Active)
        .map(|_| TenantContext::from_authenticated(org))
}

fn allowed(
    ents: &[authz::Entitlement],
    p: authz::Permission,
    path: &authz::ResourcePath,
) -> Decision {
    authz::decide(
        ents,
        &Request {
            permission: p,
            resource: path,
            now: OffsetDateTime::now_utc(),
            approved: false,
        },
    )
}

#[tokio::test]
async fn a_returning_subject_reuses_its_user_and_refreshes_the_display_name() {
    let db = TestDb::start().await;
    let first = sign_in(&db, "sub-1").await;
    let mut tx = begin(&db.app, &RlsContext::subject("sub-1")).await.unwrap();
    let again = users::find_or_create(&mut tx, "sub-1", Some("Renamed"))
        .await
        .unwrap();
    assert_eq!(first.id, again.id);
    assert_eq!(again.display_name, "Renamed");
}

#[tokio::test]
async fn a_sign_in_without_a_name_keeps_the_stored_one() {
    let db = TestDb::start().await;
    let first = sign_in(&db, "sub-1").await;
    let mut tx = begin(&db.app, &RlsContext::subject("sub-1")).await.unwrap();
    let again = users::find_or_create(&mut tx, "sub-1", None).await.unwrap();
    assert_eq!(again, first);

    drop(tx);
    let mut tx = begin(&db.app, &RlsContext::subject("sub-2")).await.unwrap();
    let unnamed = users::find_or_create(&mut tx, "sub-2", None).await.unwrap();
    assert_eq!(unnamed.display_name, "Unnamed user");
}

#[tokio::test]
async fn a_caller_cannot_create_or_see_a_user_for_another_subject() {
    let db = TestDb::start().await;
    sign_in(&db, "sub-a").await;
    sign_in(&db, "sub-b").await;

    let mut tx = begin(&db.app, &RlsContext::subject("sub-a")).await.unwrap();
    let visible: Vec<String> = sqlx::query_scalar("SELECT subject FROM users")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(visible, vec!["sub-a".to_string()]);

    let forged =
        sqlx::query("INSERT INTO users (id, subject, display_name) VALUES ($1, 'sub-evil', 'x')")
            .bind(UserId::new().0)
            .execute(&mut *tx)
            .await;
    assert!(
        forged.is_err(),
        "inserting a user for another subject must fail the policy check"
    );
}

#[tokio::test]
async fn without_any_context_no_user_is_visible() {
    let db = TestDb::start().await;
    sign_in(&db, "sub-a").await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&db.app)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn the_creator_of_an_organization_becomes_its_owner_and_the_action_is_audited() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let org = create_org(&db, &alice, "Acme").await;

    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let ents = entitlements::load(&mut tx, org, alice.id).await.unwrap();
    let path = resources::organization(org);
    assert!(allowed(&ents, ORGANIZATION_MANAGE, &path).is_allowed());
    assert!(allowed(&ents, WORKSPACE_CREATE, &path).is_allowed());
    assert_eq!(organizations::name(&mut tx, org).await.unwrap(), "Acme");

    let mut actions: Vec<String> = sqlx::query_scalar("SELECT action FROM audit_log")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    actions.sort();
    assert_eq!(
        actions,
        vec!["membership.add", "organization.create", "role.bind"]
    );
}

#[tokio::test]
async fn only_an_active_membership_yields_a_tenant_context() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let bob = sign_in(&db, "bob").await;
    let org = create_org(&db, &alice, "Acme").await;

    assert!(prove_membership(&db, &alice, org).await.is_some());
    assert!(
        prove_membership(&db, &bob, org).await.is_none(),
        "a stranger has no membership"
    );

    // A suspended member loses the proof.
    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let bob_membership = memberships::add(&mut tx, org, bob.id, by(&alice))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(prove_membership(&db, &bob, org).await.is_some());

    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    memberships::set_status(
        &mut tx,
        org,
        bob_membership,
        MembershipStatus::Suspended,
        by(&alice),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(prove_membership(&db, &bob, org).await.is_none());
}

#[tokio::test]
async fn a_member_cannot_change_its_own_membership_status() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let org = create_org(&db, &alice, "Acme").await;
    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let own = memberships::for_user(&mut tx, alice.id).await.unwrap()[0].id;
    let result =
        memberships::set_status(&mut tx, org, own, MembershipStatus::Suspended, by(&alice)).await;
    assert!(
        matches!(result, Err(TenancyError::NotFound)),
        "got {result:?}"
    );
}

#[tokio::test]
async fn membership_and_role_changes_are_audited_with_the_actor_and_request() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let bob = sign_in(&db, "bob").await;
    let org = create_org(&db, &alice, "Acme").await;

    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let m = memberships::add(&mut tx, org, bob.id, by(&alice))
        .await
        .unwrap();
    memberships::bind_role(
        &mut tx,
        org,
        binding(m, "viewer", GrantScope::Organization(org.0)),
        by(&alice),
    )
    .await
    .unwrap();
    memberships::set_status(&mut tx, org, m, MembershipStatus::Suspended, by(&alice))
        .await
        .unwrap();

    let rows: Vec<(String, Option<uuid::Uuid>, Option<String>)> = sqlx::query_as(
        "SELECT action, actor_id, request_id FROM audit_log
         WHERE action = 'membership.status'",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![(
            "membership.status".to_string(),
            Some(alice.id.0),
            Some("req_test".to_string())
        )]
    );
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    // organization.create, its own membership and role, then add, bind and status for bob.
    assert_eq!(total, 6);
}

#[tokio::test]
async fn a_role_cannot_be_bound_to_a_scope_outside_the_organization() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let bob = sign_in(&db, "bob").await;
    let org_a = create_org(&db, &alice, "Org A").await;
    let org_b = create_org(&db, &bob, "Org B").await;
    let mut tx = begin(&db.app, &member_ctx(&bob, org_b)).await.unwrap();
    let foreign_ws = hierarchy::create_workspace(&mut tx, org_b, "Theirs", by(&bob))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin(&db.app, &member_ctx(&alice, org_a)).await.unwrap();
    let own = memberships::for_user(&mut tx, alice.id).await.unwrap()[0].id;
    for scope in [
        GrantScope::Workspace(foreign_ws.0),
        GrantScope::Workspace(uuid::Uuid::now_v7()),
        GrantScope::Organization(org_b.0),
    ] {
        let result =
            memberships::bind_role(&mut tx, org_a, binding(own, "viewer", scope), by(&alice)).await;
        assert!(
            matches!(result, Err(TenancyError::NotFound)),
            "{scope:?} gave {result:?}"
        );
    }
}

#[tokio::test]
async fn a_member_of_one_organization_cannot_read_another_organizations_data() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let bob = sign_in(&db, "bob").await;
    let org_a = create_org(&db, &alice, "Org A").await;
    let org_b = create_org(&db, &bob, "Org B").await;

    let mut tx = begin(&db.app, &member_ctx(&alice, org_a)).await.unwrap();
    let ws_a = hierarchy::create_workspace(&mut tx, org_a, "Plant", by(&alice))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // Bob works in org B and tries to reach org A's workspace by id, by both organization ids.
    let mut tx = begin(&db.app, &member_ctx(&bob, org_b)).await.unwrap();
    assert!(matches!(
        resources::workspace(&mut tx, org_b, ws_a).await,
        Err(TenancyError::NotFound)
    ));
    assert!(matches!(
        resources::workspace(&mut tx, org_a, ws_a).await,
        Err(TenancyError::NotFound)
    ));
    let leaked: i64 = sqlx::query_scalar("SELECT count(*) FROM workspaces")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(leaked, 0);
    let audit_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE organization_id = $1")
            .bind(org_a.0)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(
        audit_rows, 0,
        "another organization's audit trail must be invisible"
    );
}

#[tokio::test]
async fn hierarchy_writes_need_a_tenant_context() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let org = create_org(&db, &alice, "Acme").await;
    let mut tx = begin(&db.app, &RlsContext::subject("alice")).await.unwrap();
    let result = hierarchy::create_workspace(&mut tx, org, "Sneaky", by(&alice)).await;
    assert!(
        matches!(result, Err(TenancyError::Forbidden)),
        "got {result:?}"
    );
}

#[tokio::test]
async fn a_project_cannot_point_at_another_organizations_workspace() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let bob = sign_in(&db, "bob").await;
    let org_a = create_org(&db, &alice, "Org A").await;
    let org_b = create_org(&db, &bob, "Org B").await;
    let mut tx = begin(&db.app, &member_ctx(&alice, org_a)).await.unwrap();
    let ws_a = hierarchy::create_workspace(&mut tx, org_a, "Plant", by(&alice))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin(&db.app, &member_ctx(&bob, org_b)).await.unwrap();
    let result = hierarchy::create_project(&mut tx, org_b, ws_a, "Stolen", by(&bob)).await;
    assert!(
        matches!(result, Err(TenancyError::NotFound)),
        "got {result:?}"
    );
}

#[tokio::test]
async fn a_role_cannot_be_bound_to_another_organizations_membership() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let bob = sign_in(&db, "bob").await;
    let org_a = create_org(&db, &alice, "Org A").await;
    let org_b = create_org(&db, &bob, "Org B").await;
    let mut tx = begin(&db.app, &member_ctx(&alice, org_a)).await.unwrap();
    let alice_membership = memberships::for_user(&mut tx, alice.id).await.unwrap()[0].id;
    tx.commit().await.unwrap();

    let mut tx = begin(&db.app, &member_ctx(&bob, org_b)).await.unwrap();
    let result = memberships::bind_role(
        &mut tx,
        org_b,
        binding(
            alice_membership,
            "viewer",
            GrantScope::Organization(org_b.0),
        ),
        by(&bob),
    )
    .await;
    assert!(
        matches!(result, Err(TenancyError::NotFound)),
        "got {result:?}"
    );
}

#[tokio::test]
async fn duplicate_names_conflict_and_unknown_roles_are_rejected() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let org = create_org(&db, &alice, "Acme").await;
    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    hierarchy::create_workspace(&mut tx, org, "Plant", by(&alice))
        .await
        .unwrap();
    let mut tx2 = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    tx.commit().await.unwrap();
    assert!(matches!(
        hierarchy::create_workspace(&mut tx2, org, "Plant", by(&alice)).await,
        Err(TenancyError::Conflict)
    ));

    let mut tx3 = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let m = memberships::for_user(&mut tx3, alice.id).await.unwrap()[0].id;
    let result = memberships::bind_role(
        &mut tx3,
        org,
        binding(m, "superuser", GrantScope::Organization(org.0)),
        by(&alice),
    )
    .await;
    assert!(matches!(result, Err(TenancyError::NotFound)));
}

#[tokio::test]
async fn a_project_scoped_developer_deploys_to_staging_but_not_production() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let dave = sign_in(&db, "dave").await;
    let org = create_org(&db, &alice, "Acme").await;

    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let ws = hierarchy::create_workspace(&mut tx, org, "Plant", by(&alice))
        .await
        .unwrap();
    let project = hierarchy::create_project(&mut tx, org, ws, "Cooling", by(&alice))
        .await
        .unwrap();
    let staging = hierarchy::create_environment(
        &mut tx,
        org,
        project,
        "staging",
        EnvironmentKind::Staging,
        by(&alice),
    )
    .await
    .unwrap();
    let production = hierarchy::create_environment(
        &mut tx,
        org,
        project,
        "production",
        EnvironmentKind::Production,
        by(&alice),
    )
    .await
    .unwrap();
    let dave_membership = memberships::add(&mut tx, org, dave.id, by(&alice))
        .await
        .unwrap();
    memberships::bind_role(
        &mut tx,
        org,
        binding(
            dave_membership,
            "integration_developer",
            GrantScope::Project(project.0),
        ),
        by(&alice),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let ctx = prove_membership(&db, &dave, org).await.unwrap();
    let mut tx = begin(
        &db.app,
        &RlsContext::member(dave.subject.clone(), dave.id.0, ctx),
    )
    .await
    .unwrap();
    let ents = entitlements::load(&mut tx, org, dave.id).await.unwrap();
    let staging_path = resources::environment(&mut tx, org, staging).await.unwrap();
    let prod_path = resources::environment(&mut tx, org, production)
        .await
        .unwrap();

    assert!(allowed(&ents, DEPLOYMENT_CREATE, &staging_path).is_allowed());
    assert_eq!(
        allowed(&ents, DEPLOYMENT_CREATE, &prod_path),
        Decision::Deny(DenyReason::ProductionNotAllowed)
    );
    assert_eq!(
        allowed(&ents, DEPLOYMENT_PROMOTE, &prod_path),
        Decision::Deny(DenyReason::NoGrant)
    );
    // The grant is limited to this project; the organization itself is out of reach.
    assert!(!allowed(&ents, ORGANIZATION_MANAGE, &resources::organization(org)).is_allowed());
}

#[tokio::test]
async fn expired_bindings_and_suspended_members_grant_nothing() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let erin = sign_in(&db, "erin").await;
    let org = create_org(&db, &alice, "Acme").await;

    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let m = memberships::add(&mut tx, org, erin.id, by(&alice))
        .await
        .unwrap();
    memberships::bind_role(
        &mut tx,
        org,
        RoleBinding {
            expires_at: Some(OffsetDateTime::now_utc() - Duration::hours(1)),
            ..binding(m, "project_admin", GrantScope::Organization(org.0))
        },
        by(&alice),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin(&db.app, &member_ctx(&erin, org)).await.unwrap();
    let ents = entitlements::load(&mut tx, org, erin.id).await.unwrap();
    assert_eq!(
        allowed(&ents, PROJECT_MANAGE, &resources::organization(org)),
        Decision::Deny(DenyReason::Expired)
    );
    drop(tx);

    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    memberships::set_status(&mut tx, org, m, MembershipStatus::Suspended, by(&alice))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut tx = begin(&db.app, &member_ctx(&erin, org)).await.unwrap();
    assert!(
        entitlements::load(&mut tx, org, erin.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn two_owners_suspending_each_other_cannot_both_succeed() {
    let db = TestDb::start().await;
    let alice = sign_in(&db, "alice").await;
    let olga = sign_in(&db, "olga").await;
    let org = create_org(&db, &alice, "Acme").await;
    let mut tx = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let alice_membership = memberships::for_user(&mut tx, alice.id).await.unwrap()[0].id;
    let olga_membership = memberships::add(&mut tx, org, olga.id, by(&alice))
        .await
        .unwrap();
    memberships::bind_role(
        &mut tx,
        org,
        binding(
            olga_membership,
            "organization_owner",
            GrantScope::Organization(org.0),
        ),
        by(&alice),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Alice suspends Olga and keeps the transaction open.
    let mut first = begin(&db.app, &member_ctx(&alice, org)).await.unwrap();
    let as_alice = Admin {
        organization: org,
        actor: by(&alice),
    };
    administration::set_status(
        &mut first,
        as_alice,
        olga_membership,
        MembershipStatus::Suspended,
    )
    .await
    .unwrap();

    // Olga tries to suspend Alice at the same time. She has to wait for Alice's change, and
    // then finds that she no longer holds anything.
    let app = db.app.clone();
    let olga_ctx = member_ctx(&olga, org);
    let olga_id = olga.id;
    let second = tokio::spawn(async move {
        let mut tx = begin(&app, &olga_ctx).await.unwrap();
        let as_olga = Admin {
            organization: org,
            actor: Actor {
                user: olga_id,
                request_id: None,
            },
        };
        administration::set_status(
            &mut tx,
            as_olga,
            alice_membership,
            MembershipStatus::Suspended,
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!second.is_finished(), "the second change must wait");
    first.commit().await.unwrap();

    let outcome = second.await.unwrap();
    assert!(
        matches!(outcome, Err(TenancyError::Forbidden)),
        "got {outcome:?}"
    );
    assert!(prove_membership(&db, &alice, org).await.is_some());
    assert!(prove_membership(&db, &olga, org).await.is_none());
}
