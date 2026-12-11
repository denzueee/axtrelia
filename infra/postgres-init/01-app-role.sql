-- Local development only. Creates the restricted application role and a login that belongs to it.
-- The service must connect as this login: a superuser would bypass row-level security.
CREATE ROLE axtrelia_app NOLOGIN;
CREATE ROLE axtrelia_user LOGIN PASSWORD 'axtrelia_dev' IN ROLE axtrelia_app;