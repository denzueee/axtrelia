//! A real Keycloak in Docker with the development realm from `infra/keycloak`, for proving that
//! tokens from an actual OpenID Connect provider pass the verifier.

use std::time::Duration;

use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};

/// Keep in step with `compose.yaml`.
const IMAGE: &str = "quay.io/keycloak/keycloak";
const TAG: &str = "26.8.2";

const REALM: &[u8] = include_bytes!("../../../../infra/keycloak/axtrelia-dev-realm.json");

pub struct TestKeycloak {
    _container: ContainerAsync<GenericImage>,
    /// Base URL of the development realm, which is also its issuer.
    pub realm_url: String,
}

impl TestKeycloak {
    pub async fn start() -> TestKeycloak {
        let container = GenericImage::new(IMAGE, TAG)
            .with_exposed_port(8080.tcp())
            .with_wait_for(WaitFor::message_on_stdout("Listening on:"))
            .with_copy_to(
                "/opt/keycloak/data/import/axtrelia-dev-realm.json",
                REALM.to_vec(),
            )
            .with_cmd(["start-dev", "--import-realm"])
            .with_startup_timeout(Duration::from_secs(240))
            .start()
            .await
            .expect("start keycloak container (is Docker running?)");
        let host = container.get_host().await.expect("host");
        let port = container
            .get_host_port_ipv4(8080.tcp())
            .await
            .expect("port");
        TestKeycloak {
            realm_url: format!("http://{host}:{port}/realms/axtrelia-dev"),
            _container: container,
        }
    }
}
