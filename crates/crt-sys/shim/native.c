#include "native.h"
#include <aws/auth/auth.h>
#include <aws/auth/signable.h>
#include <aws/auth/signing.h>
#include <aws/auth/signing_result.h>
#include <aws/common/allocator.h>
#include <aws/common/clock.h>
#include <aws/common/date_time.h>
#include <aws/common/error.h>
#include <aws/common/log_channel.h>
#include <aws/common/log_formatter.h>
#include <aws/common/log_writer.h>
#include <aws/common/logging.h>
#include <aws/common/mutex.h>
#include <aws/common/string.h>
#include <aws/common/thread.h>
#include <aws/common/uri.h>
#include <aws/common/xml_parser.h>
#include <aws/http/connection.h>
#include <aws/http/connection_manager.h>
#include <aws/http/proxy.h>
#include <aws/io/channel.h>
#include <aws/io/socket.h>
#include <aws/io/socket_channel_handler.h>
#include <aws/io/stream.h>
#include <aws/io/retry_strategy.h>
#include <aws/s3/s3.h>
#include <stdio.h>
#include <string.h>
#ifndef _WIN32
#include <poll.h>
#endif

bool zaws_platform(double *recommended_gbps) {
    *recommended_gbps = 0;
    const struct aws_s3_platform_info *info = aws_s3_get_current_platform_info();
    if (!info) return false;
    *recommended_gbps = info->max_throughput_gbps;
    return info->has_recommended_configuration;
}

struct zaws_proxy {
    struct aws_uri uri;
    bool uri_initialized;
    /* Borrowed by aws_s3_client_new, which copies them. */
    struct aws_http_proxy_options options;
    struct aws_tls_connection_options tls_options;
};
struct zaws_proxy_options {
    struct aws_byte_cursor url;
    /* HTTPS destinations require CONNECT; HTTP destinations use forwarding. */
    bool destination_tls;
    const struct aws_tls_connection_options *tls_options;
    bool verify_peer;
    /* How long a tunnel's proxy may take to answer CONNECT. */
    uint32_t connect_timeout_ms;
};
struct zaws_runtime {
    struct aws_allocator *allocator;
    struct aws_uri endpoint;
    struct aws_string *region, *signing_region;
    struct aws_event_loop_group *event_loop;
    struct aws_host_resolver *resolver;
    struct aws_client_bootstrap *bootstrap;
    struct aws_credentials_provider *credentials;
    struct aws_credentials *anonymous;
    aws_simple_completion_callback *credentials_shutdown;
    void *credentials_shutdown_data;
    struct aws_string *user_agent;
    bool request_checksum, response_checksum;
    struct aws_tls_ctx *tls;
    struct aws_tls_connection_options tls_options;
    struct proxy_env_var_settings s3_proxy_env;
    struct zaws_proxy proxy;
    struct aws_signing_config_aws signing;
    struct aws_s3_client *client;
    struct zaws_runtime_snapshot snapshot;
    struct zaws_credentials_snapshot credentials_snapshot;
    bool endpoint_live;
};
struct zaws_runtime *zaws_runtime_allocate(void) {
    struct aws_allocator *allocator = rust_crt_allocator();
    struct zaws_runtime *runtime = aws_mem_calloc(allocator, 1, sizeof(*runtime));
    if (runtime) runtime->allocator = allocator;
    return runtime;
}

/* A tunnel whose proxy must answer CONNECT within a timeout.
 *
 * aws-c-http times a tunnel's TCP connect and its TLS handshakes, but not the CONNECT between them:
 * it builds the proxy connection without monitoring or a first-byte timeout (proxy_connection.c,
 * `s_create_tunneling_connection`). A proxy that takes the connection and never answers would hold
 * the request, and the release of the bootstrap that waits for the channel, until it lets go. This
 * strategy wraps the tunnel's own (basic auth, or none) and, as the CONNECT is sent, schedules a
 * task on the proxy connection's channel that shuts the channel down unless a status arrived first.
 * aws-c-http then fails the connection's setup, as for a proxy that closed it.
 *
 * aws-c-http hands the negotiator no handle on that connection, only its private proxy state
 * (`struct aws_http_proxy_user_data`, aws/http/private/proxy_impl.h). The shim compiles against
 * that header only where build.rs defines ZAWS_PROXY_STATE: a static CRT whose prefix carries the
 * header from the pinned source that built it (aws-c-http d19eabf4), so the layout read is the
 * layout linked. A pin bump fails the build until this code is checked against the new commit
 * (build.rs, PROXY_STATE_REVIEWED): a change in what the fields mean would compile. Elsewhere, a
 * shared system CRT in particular, the strategy only forwards and the CONNECT is sent untimed, as
 * aws-c-http sends it; crt::http's Rust backstop still bounds its own requests. As a second line,
 * the state is read only when it checks out: the allocator the negotiator was built with, a CONNECT
 * being made, no status or error yet, and a connection whose channel runs this thread.
 *
 * Delete the deadline once aws-c-http monitors the proxy connection or gives it a first-byte
 * timeout (proxy_connection.c marks the monitoring options "ToDo"). */
#ifdef ZAWS_PROXY_STATE
#include <aws/http/private/proxy_impl.h>
#endif
struct zaws_http_pool;
struct zaws_tunnel_strategy {
    struct aws_http_proxy_strategy base;
    struct aws_allocator *allocator;
    struct aws_http_proxy_strategy *auth;
    uint32_t timeout_ms;
    /* The pool whose connections the tunnel carries, if any, unowned: a pool outlives its manager,
     * which outlives every connection it is making (s_tunnel_setup_client_tls). */
    struct zaws_http_pool *pool;
};
/* One CONNECT's deadline. The task and the negotiator each hold a reference; both run on the
 * channel's thread, the negotiator's release excepted, which only drops its reference. */
struct zaws_connect_deadline {
    struct aws_channel_task task;
    struct aws_channel *channel;
    struct aws_allocator *allocator;
    struct aws_atomic_var refs;
    bool answered;
};
struct zaws_tunnel_negotiator {
    struct aws_http_proxy_negotiator base;
    struct aws_allocator *allocator;
    struct aws_http_proxy_negotiator *auth;
    uint32_t timeout_ms;
    struct zaws_connect_deadline *deadline;
    struct zaws_http_pool *pool;
    /* aws-c-http's own handshake callback for the server through the tunnel, which the pool's
     * hook runs ahead of (s_tunnel_setup_client_tls). */
    aws_tls_on_negotiation_result_fn *on_origin_negotiated;
    void *origin_user_data;
};
static void s_deadline_release(struct zaws_connect_deadline *d) {
    if (d && aws_atomic_fetch_sub(&d->refs, 1) == 1) aws_mem_release(d->allocator, d);
}
#ifdef ZAWS_PROXY_STATE
/* Runs once: on time, or cancelled with the channel's shutdown, when the channel is not touched. */
static void s_deadline_task(struct aws_channel_task *task, void *arg, enum aws_task_status status) {
    (void)task;
    struct zaws_connect_deadline *d = arg;
    if (status == AWS_TASK_STATUS_RUN_READY && !d->answered) {
        AWS_LOGF_ERROR(AWS_LS_HTTP_CONNECTION, "id=%p: proxy did not answer CONNECT in time", (void *)d->channel);
        aws_channel_shutdown(d->channel, AWS_IO_SOCKET_TIMEOUT);
    }
    s_deadline_release(d);
}
#endif
/* Schedules the CONNECT's deadline, where the proxy state is compiled in and checks out.
 *
 * Only a CONNECT with no status yet is armed, which leaves the retries after a 407 as follows.
 * - On the same connection (AWS_HPNRD_CURRENT_CONNECTION), aws-c-http keeps the 407 status, so
 *   the retried CONNECT goes out untimed.
 * - On a new connection (AWS_HPNRD_NEW_CONNECTION), aws-c-http reuses this negotiator with a reset
 *   state, so the CONNECT gets a deadline of its own. Marking the last one answered then writes it
 *   from the new channel's thread while the old channel's task may read it.
 * Neither is reachable today: basic auth and none answer AWS_HPNRD_STOP, and only the NTLM and
 * sequence strategies retry, which the shim does not build. Before wrapping one, time a retry on
 * the same connection and give each connection its own deadline state. */
static void s_tunnel_arm(struct zaws_tunnel_negotiator *n, void *internal_proxy_user_data) {
#ifdef ZAWS_PROXY_STATE
    const struct aws_http_proxy_user_data *ud = internal_proxy_user_data;
    if (!n->timeout_ms || ud->allocator != n->allocator || ud->state != AWS_PBS_HTTP_CONNECT ||
        ud->error_code || ud->connect_status_code != AWS_HTTP_STATUS_CODE_UNKNOWN || !ud->proxy_connection) return;
    struct aws_channel *channel = aws_http_connection_get_channel(ud->proxy_connection);
    if (!channel || !aws_channel_thread_is_callers_thread(channel)) return;
    uint64_t now = 0;
    if (aws_channel_current_clock_time(channel, &now)) return;
    struct zaws_connect_deadline *d = aws_mem_calloc(n->allocator, 1, sizeof(*d));
    if (!d) return;
    d->channel = channel; d->allocator = n->allocator;
    aws_atomic_init_int(&d->refs, 2);
    aws_channel_task_init(&d->task, s_deadline_task, d, "zaws_connect_deadline");
    if (n->deadline) n->deadline->answered = true;
    s_deadline_release(n->deadline);
    n->deadline = d;
    aws_channel_schedule_task_future(channel, &d->task, now + aws_timestamp_convert(n->timeout_ms, AWS_TIMESTAMP_MILLIS, AWS_TIMESTAMP_NANOS, NULL));
#else
    (void)n;
    (void)internal_proxy_user_data;
#endif
}
static const struct aws_http_proxy_negotiator_tunnelling_vtable *s_auth_vtable(const struct zaws_tunnel_negotiator *n) {
    return n->auth ? n->auth->strategy_vtable.tunnelling_vtable : NULL;
}
static void s_tunnel_transform(struct aws_http_proxy_negotiator *negotiator, struct aws_http_message *message, aws_http_proxy_negotiation_terminate_fn *terminate, aws_http_proxy_negotiation_http_request_forward_fn *forward, void *internal_proxy_user_data) {
    struct zaws_tunnel_negotiator *n = negotiator->impl;
    s_tunnel_arm(n, internal_proxy_user_data);
    const struct aws_http_proxy_negotiator_tunnelling_vtable *auth = s_auth_vtable(n);
    if (auth) {
        auth->connect_request_transform(n->auth, message, terminate, forward, internal_proxy_user_data);
    } else {
        forward(message, internal_proxy_user_data);
    }
}
static int s_tunnel_on_headers(struct aws_http_proxy_negotiator *negotiator, enum aws_http_header_block block, const struct aws_http_header *headers, size_t count) {
    struct zaws_tunnel_negotiator *n = negotiator->impl;
    const struct aws_http_proxy_negotiator_tunnelling_vtable *auth = s_auth_vtable(n);
    return auth && auth->on_incoming_headers_callback ? auth->on_incoming_headers_callback(n->auth, block, headers, count) : AWS_OP_SUCCESS;
}
static int s_tunnel_on_status(struct aws_http_proxy_negotiator *negotiator, enum aws_http_status_code status) {
    struct zaws_tunnel_negotiator *n = negotiator->impl;
    if (n->deadline) n->deadline->answered = true;
    const struct aws_http_proxy_negotiator_tunnelling_vtable *auth = s_auth_vtable(n);
    return auth && auth->on_status_callback ? auth->on_status_callback(n->auth, status) : AWS_OP_SUCCESS;
}
static int s_tunnel_on_body(struct aws_http_proxy_negotiator *negotiator, const struct aws_byte_cursor *data) {
    struct zaws_tunnel_negotiator *n = negotiator->impl;
    const struct aws_http_proxy_negotiator_tunnelling_vtable *auth = s_auth_vtable(n);
    return auth && auth->on_incoming_body_callback ? auth->on_incoming_body_callback(n->auth, data) : AWS_OP_SUCCESS;
}
static enum aws_http_proxy_negotiation_retry_directive s_tunnel_retry(struct aws_http_proxy_negotiator *negotiator) {
    struct zaws_tunnel_negotiator *n = negotiator->impl;
    const struct aws_http_proxy_negotiator_tunnelling_vtable *auth = s_auth_vtable(n);
    return auth && auth->get_retry_directive ? auth->get_retry_directive(n->auth) : AWS_HPNRD_STOP;
}
static struct aws_http_proxy_negotiator_tunnelling_vtable s_tunnel_negotiator_vtable = {
    .connect_request_transform = s_tunnel_transform,
    .on_incoming_headers_callback = s_tunnel_on_headers,
    .on_status_callback = s_tunnel_on_status,
    .on_incoming_body_callback = s_tunnel_on_body,
    .get_retry_directive = s_tunnel_retry,
};
static void s_tunnel_negotiator_destroy(void *object) {
    struct zaws_tunnel_negotiator *n = object;
    s_deadline_release(n->deadline);
    aws_http_proxy_negotiator_release(n->auth);
    aws_mem_release(n->allocator, n);
}
static struct aws_http_proxy_negotiator *s_tunnel_create_negotiator(struct aws_http_proxy_strategy *strategy, struct aws_allocator *allocator) {
    struct zaws_tunnel_strategy *s = strategy->impl;
    struct zaws_tunnel_negotiator *n = aws_mem_calloc(allocator, 1, sizeof(*n));
    if (!n) return NULL;
    n->allocator = allocator;
    n->timeout_ms = s->timeout_ms;
    n->pool = s->pool;
    if (s->auth && !(n->auth = aws_http_proxy_strategy_create_negotiator(s->auth, allocator))) {
        aws_mem_release(allocator, n);
        return NULL;
    }
    n->base.impl = n;
    n->base.strategy_vtable.tunnelling_vtable = &s_tunnel_negotiator_vtable;
    aws_ref_count_init(&n->base.ref_count, n, s_tunnel_negotiator_destroy);
    return &n->base;
}
static struct aws_http_proxy_strategy_vtable s_tunnel_strategy_vtable = { .create_negotiator = s_tunnel_create_negotiator };
static void s_tunnel_strategy_destroy(void *object) {
    struct zaws_tunnel_strategy *s = object;
    aws_http_proxy_strategy_release(s->auth);
    aws_mem_release(s->allocator, s);
}
/* Takes `auth`, which may be NULL, and releases it on failure too. */
static struct aws_http_proxy_strategy *s_tunnel_strategy_new(struct aws_allocator *allocator, struct aws_http_proxy_strategy *auth, uint32_t timeout_ms, struct zaws_http_pool *pool) {
    struct zaws_tunnel_strategy *s = aws_mem_calloc(allocator, 1, sizeof(*s));
    if (!s) {
        aws_http_proxy_strategy_release(auth);
        return NULL;
    }
    s->allocator = allocator; s->auth = auth; s->timeout_ms = timeout_ms; s->pool = pool;
    s->base.impl = s;
    s->base.vtable = &s_tunnel_strategy_vtable;
    s->base.proxy_connection_type = AWS_HPCT_HTTP_TUNNEL;
    aws_ref_count_init(&s->base.ref_count, s, s_tunnel_strategy_destroy);
    return &s->base;
}
/* The strategy that authenticates to the proxy, if any: a tunnel's is inside its timed one. */
static const struct aws_http_proxy_strategy *s_proxy_auth(const struct aws_http_proxy_strategy *strategy) {
    if (strategy && strategy->vtable == &s_tunnel_strategy_vtable) return ((const struct zaws_tunnel_strategy *)strategy->impl)->auth;
    return strategy;
}

/* The port urllib3 gives a proxy URL that names none, or port 0: 443 for an `https` proxy and 80
 * for every other, a scheme-less URL included. The CRT's URI parser leaves such a port 0, which no
 * socket connects to. */
static uint32_t s_default_proxy_port(bool proxy_tls) {
    return proxy_tls ? 443 : 80;
}
static void s_proxy_clean_up(struct zaws_proxy *p) {
    aws_http_proxy_strategy_release(p->options.proxy_strategy);
    aws_tls_connection_options_clean_up(&p->tls_options);
    if (p->uri_initialized) aws_uri_clean_up(&p->uri);
    AWS_ZERO_STRUCT(*p);
}
static int s_proxy_init_tls(struct zaws_proxy *p, struct aws_allocator *allocator, const struct zaws_proxy_options *o) {
    if (o->tls_options) {
        if (aws_tls_connection_options_copy(&p->tls_options, o->tls_options)) return AWS_OP_ERR;
    } else {
        struct aws_tls_ctx_options options;
        aws_tls_ctx_options_init_default_client(&options, allocator);
        aws_tls_ctx_options_set_verify_peer(&options, o->verify_peer);
        struct aws_tls_ctx *ctx = aws_tls_client_ctx_new(allocator, &options);
        aws_tls_ctx_options_clean_up(&options);
        if (!ctx) return AWS_OP_ERR;
        aws_tls_connection_options_init_from_ctx(&p->tls_options, ctx);
        aws_tls_ctx_release(ctx);
    }
    return aws_tls_connection_options_set_server_name(&p->tls_options, allocator, &p->uri.host_name);
}
static int s_proxy_init(struct zaws_proxy *p, struct aws_allocator *allocator, const struct zaws_proxy_options *o) {
    AWS_ZERO_STRUCT(*p);
    if (!o->url.len) return AWS_OP_SUCCESS;
    if (aws_uri_init_parse(&p->uri, allocator, &o->url)) return AWS_OP_ERR;
    p->uri_initialized = true;
    /* A URL without `scheme://` leaves the scheme cursor empty. */
    bool proxy_tls = aws_byte_cursor_eq_c_str_ignore_case(&p->uri.scheme, "https");
    p->options.host = p->uri.host_name;
    p->options.port = p->uri.port ? p->uri.port : s_default_proxy_port(proxy_tls);
    p->options.connection_type = o->destination_tls ? AWS_HPCT_HTTP_TUNNEL : AWS_HPCT_HTTP_FORWARD;
    if (proxy_tls) {
        if (s_proxy_init_tls(p, allocator, o)) goto fail;
        p->options.tls_options = &p->tls_options;
    }
    if (p->uri.password.len) {
        struct aws_http_proxy_strategy_basic_auth_options auth = {
            .proxy_connection_type = p->options.connection_type,
            .user_name = p->uri.user, .password = p->uri.password,
        };
        p->options.proxy_strategy = aws_http_proxy_strategy_new_basic_auth(allocator, &auth);
        if (!p->options.proxy_strategy) goto fail;
    }
    if (o->destination_tls) {
        p->options.proxy_strategy = s_tunnel_strategy_new(allocator, p->options.proxy_strategy, o->connect_timeout_ms, NULL);
        if (!p->options.proxy_strategy) goto fail;
    }
    return AWS_OP_SUCCESS;
fail:
    s_proxy_clean_up(p);
    return AWS_OP_ERR;
}
static const struct aws_http_proxy_options *s_proxy_connection_options(const struct zaws_proxy *p) {
    return p->uri_initialized ? &p->options : NULL;
}

static int s_initialize_endpoint(struct zaws_runtime *r, const struct zaws_runtime_options *o) {
    if (!o->endpoint.len || aws_uri_init_parse(&r->endpoint, r->allocator, &o->endpoint)) return AWS_OP_ERR;
    r->endpoint_live = true;
    if (!r->endpoint.authority.len || r->endpoint.query_string.len) return aws_raise_error(AWS_ERROR_INVALID_ARGUMENT);
    return AWS_OP_SUCCESS;
}
static void s_release_endpoint(struct zaws_runtime *r) {
    if (r->endpoint_live) { aws_uri_clean_up(&r->endpoint); r->endpoint_live = false; }
}
static int s_allocate_region(struct zaws_runtime *r, const struct zaws_runtime_options *o) {
    r->region = aws_string_new_from_cursor(r->allocator, &o->region);
    r->signing_region = aws_string_new_from_cursor(r->allocator, &o->signing_region);
    r->user_agent = aws_string_new_from_cursor(r->allocator, &o->user_agent);
    r->request_checksum = o->request_checksum;
    r->response_checksum = o->response_checksum;
    return r->region && r->signing_region && r->user_agent ? AWS_OP_SUCCESS : AWS_OP_ERR;
}
static void s_free_region(struct zaws_runtime *r) {
    aws_string_destroy(r->user_agent); r->user_agent = NULL;
    aws_string_destroy(r->signing_region); r->signing_region = NULL;
    aws_string_destroy(r->region); r->region = NULL;
}
static int s_create_event_loop(struct zaws_runtime *r, const struct zaws_runtime_options *o, aws_simple_completion_callback *cb, void *data) {
    r->event_loop = rust_crt_event_loop_new(r->allocator, o->event_loop_count, cb, data);
    return r->event_loop ? AWS_OP_SUCCESS : AWS_OP_ERR;
}
static void s_release_event_loop(struct zaws_runtime *r) {
    aws_event_loop_group_release(r->event_loop); r->event_loop = NULL;
}
static int s_create_resolver(struct zaws_runtime *r, aws_simple_completion_callback *cb, void *data) {
    r->resolver = rust_crt_resolver_new(r->allocator, r->event_loop, cb, data);
    return r->resolver ? AWS_OP_SUCCESS : AWS_OP_ERR;
}
static void s_release_resolver(struct zaws_runtime *r) {
    aws_host_resolver_release(r->resolver); r->resolver = NULL;
}
static int s_create_bootstrap(struct zaws_runtime *r, aws_simple_completion_callback *cb, void *data) {
    r->bootstrap = rust_crt_bootstrap_new(r->allocator, r->event_loop, r->resolver, cb, data);
    return r->bootstrap ? AWS_OP_SUCCESS : AWS_OP_ERR;
}
static void s_release_bootstrap(struct zaws_runtime *r) {
    aws_client_bootstrap_release(r->bootstrap); r->bootstrap = NULL;
}
static int s_configure_tls(struct aws_tls_ctx_options *options, const struct zaws_runtime_options *o) {
    aws_tls_ctx_options_set_verify_peer(options, o->verify_peer);
    if (o->ca_bundle) {
        if (aws_tls_ctx_options_override_default_trust_store_from_path(options, NULL, o->ca_bundle)) return ZAWS_TRUST_FILE_REJECTED;
    } else if (o->ca_pem.len) {
        return aws_tls_ctx_options_override_default_trust_store(options, &o->ca_pem);
    }
    return AWS_OP_SUCCESS;
}
static int s_create_tls_context(struct zaws_runtime *r, const struct zaws_runtime_options *o) {
    struct aws_tls_ctx_options options;
    aws_tls_ctx_options_init_default_client(&options, r->allocator);
    int rc = s_configure_tls(&options, o);
    if (!rc) r->tls = aws_tls_client_ctx_new(r->allocator, &options);
    aws_tls_ctx_options_clean_up(&options);
    if (rc) return rc;
    if (!r->tls) return AWS_OP_ERR;
    aws_tls_connection_options_init_from_ctx(&r->tls_options, r->tls);
    return AWS_OP_SUCCESS;
}
static void s_release_tls_context(struct zaws_runtime *r) {
    aws_tls_connection_options_clean_up(&r->tls_options);
    aws_tls_ctx_release(r->tls); r->tls = NULL;
}
static int s_create_credentials(struct zaws_runtime *r, const struct zaws_runtime_options *o, aws_simple_completion_callback *cb, void *data) {
    r->credentials_shutdown = cb;
    r->credentials_shutdown_data = data;
    if (o->no_sign_request) {
        r->anonymous = aws_credentials_new_anonymous(r->allocator);
        return r->anonymous ? AWS_OP_SUCCESS : AWS_OP_ERR;
    }
    if (!o->credentials_delegate) return aws_raise_error(AWS_ERROR_INVALID_ARGUMENT);
    struct aws_credentials_provider_delegate_options delegate = {
        .shutdown_options = { .shutdown_callback = cb, .shutdown_user_data = data },
        .get_credentials = o->credentials_delegate, .delegate_user_data = o->credentials_delegate_data,
    };
    r->credentials_snapshot = (struct zaws_credentials_snapshot) { .delegate = true };
    r->credentials = aws_credentials_provider_new_delegate(r->allocator, &delegate);
    return r->credentials ? AWS_OP_SUCCESS : AWS_OP_ERR;
}
void zaws_credentials_complete(aws_on_get_credentials_callback_fn *callback, void *callback_data, const struct zaws_credentials_view *view) {
    struct aws_credentials *credentials = NULL;
    int error = AWS_AUTH_CREDENTIALS_PROVIDER_DELEGATE_FAILURE;
    if (view) {
        struct aws_credentials_options options = {
            .access_key_id_cursor = view->access_key_id, .secret_access_key_cursor = view->secret_access_key,
            .session_token_cursor = view->session_token, .account_id_cursor = view->account_id,
            .expiration_timepoint_seconds = view->expiration_timepoint_seconds,
        };
        credentials = aws_credentials_new_with_options(rust_crt_allocator(), &options);
        if (!credentials) error = aws_last_error();
    }
    /* The callback takes its own reference. */
    callback(credentials, credentials ? AWS_ERROR_SUCCESS : error, callback_data);
    aws_credentials_release(credentials);
}
static void s_release_credentials(struct zaws_runtime *r) {
    if (r->anonymous) {
        aws_credentials_release(r->anonymous); r->anonymous = NULL;
        r->credentials_shutdown(r->credentials_shutdown_data);
        return;
    }
    aws_credentials_provider_release(r->credentials); r->credentials = NULL;
}
static int s_create_client_proxy(struct zaws_runtime *r, const struct zaws_runtime_options *o, bool destination_tls) {
    struct zaws_proxy_options options = {
        .url = o->proxy_url, .destination_tls = destination_tls,
        .tls_options = r->tls ? &r->tls_options : NULL, .verify_peer = o->verify_peer,
        /* The S3 client's own connect timeout, 3 seconds when it is 0 (s3_endpoint.c). */
        .connect_timeout_ms = o->connect_timeout_ms ? o->connect_timeout_ms : 3000,
    };
    return s_proxy_init(&r->proxy, r->allocator, &options);
}
static void s_configure_signing(struct zaws_runtime *r) {
    if (r->anonymous) {
        r->signing.config_type = AWS_SIGNING_CONFIG_AWS;
        r->signing.algorithm = AWS_SIGNING_ALGORITHM_V4;
        r->signing.region = aws_byte_cursor_from_string(r->signing_region);
        r->signing.service = aws_byte_cursor_from_c_str("s3");
        r->signing.signed_body_header = AWS_SBHT_X_AMZ_CONTENT_SHA256;
        r->signing.signed_body_value = aws_byte_cursor_from_c_str("UNSIGNED-PAYLOAD");
        r->signing.credentials = r->anonymous;
    } else {
        aws_s3_init_default_signing_config(&r->signing, aws_byte_cursor_from_string(r->signing_region), r->credentials);
    }
}
static int s_create_retry_strategy(struct zaws_runtime *r, const struct zaws_runtime_options *o, struct aws_retry_strategy **out) {
    *out = NULL;
    if (!o->max_attempts) return AWS_OP_SUCCESS;
    struct aws_standard_retry_options retry = {0};
    retry.backoff_retry_options.el_group = r->event_loop;
    retry.backoff_retry_options.max_retries = o->max_attempts - 1;
    *out = aws_retry_strategy_new_standard(r->allocator, &retry);
    return *out ? AWS_OP_SUCCESS : AWS_OP_ERR;
}
/* Storage s_configure_client_options points the client config into, which must outlive
 * aws_s3_client_new; the client copies both. */
struct client_config_storage {
    /* Zeroed: SO_KEEPALIVE with the system's timings. */
    struct aws_s3_tcp_keep_alive_options keep_alive;
    struct aws_s3_file_io_options file_io;
};
static void s_configure_client_options(struct aws_s3_client_config *config, struct client_config_storage *storage, const struct zaws_runtime_options *o, struct aws_retry_strategy *retry_strategy) {
    config->retry_strategy = retry_strategy;
    config->throughput_target_gbps = o->throughput_target_gbps > 0 ? o->throughput_target_gbps : 10.0;
    config->memory_limit_in_bytes = o->memory_limit;
    config->connect_timeout_ms = o->connect_timeout_ms;
    config->tcp_keep_alive_options = o->keep_alive ? &storage->keep_alive : NULL;
    config->part_size = o->part_size;
    config->multipart_upload_threshold = o->multipart_upload_threshold;
    config->max_active_connections_override = o->max_connections;
    if (o->has_file_io) {
        storage->file_io = (struct aws_s3_file_io_options) { .should_stream = o->file_should_stream,
            .disk_throughput_gbps = o->disk_throughput_gbps, .direct_io = o->file_direct_io };
        config->fio_opts = &storage->file_io;
    }
    config->buffer_pool_factory_fn = o->pool_factory;
    config->buffer_pool_user_data = o->pool_data;
}
static void s_record_client_snapshot(struct zaws_runtime *r, const struct aws_s3_client_config *config, const struct zaws_runtime_options *o) {
    const struct aws_s3_file_io_options none = {0};
    const struct aws_s3_file_io_options *fio = config->fio_opts ? config->fio_opts : &none;
    r->snapshot = (struct zaws_runtime_snapshot) {
        .part_size = config->part_size, .max_part_size = config->max_part_size,
        .multipart_threshold = config->multipart_upload_threshold, .memory_limit = config->memory_limit_in_bytes,
        .throughput_gbps = config->throughput_target_gbps,
        .disk_gbps = fio->disk_throughput_gbps, .max_connections = config->max_active_connections_override,
        .connect_timeout_ms = config->connect_timeout_ms, .max_retries = o->max_attempts ? o->max_attempts - 1 : 0,
        .anonymous = r->anonymous != NULL, .shared_tls = config->tls_connection_options == &r->tls_options && r->tls != NULL,
        .verify_peer = r->tls_options.ctx != NULL && o->verify_peer, .keep_alive = config->tcp_keep_alive_options != NULL,
        .file_io = config->fio_opts != NULL, .stream = fio->should_stream, .direct = fio->direct_io,
        .request_checksum = r->request_checksum, .response_checksum = r->response_checksum,
    };
}
static int s_create_client(struct zaws_runtime *r, const struct zaws_runtime_options *o, aws_simple_completion_callback *cb, void *data) {
    bool tls = aws_byte_cursor_eq_c_str_ignore_case(&r->endpoint.scheme, "https");
    if (!tls && !aws_byte_cursor_eq_c_str_ignore_case(&r->endpoint.scheme, "http")) return aws_raise_error(AWS_ERROR_INVALID_ARGUMENT);
    if (s_create_client_proxy(r, o, tls)) return AWS_OP_ERR;
    s_configure_signing(r);
    struct aws_retry_strategy *retry_strategy = NULL;
    if (s_create_retry_strategy(r, o, &retry_strategy)) {
        s_proxy_clean_up(&r->proxy);
        return ZAWS_CLIENT_FAILED_WITH_PROXY;
    }
    struct aws_s3_client_config config = {0};
    struct client_config_storage storage = {0};
    s_configure_client_options(&config, &storage, o, retry_strategy);
    config.region = aws_byte_cursor_from_string(r->region);
    config.client_bootstrap = r->bootstrap;
    config.tls_mode = tls ? AWS_MR_TLS_ENABLED : AWS_MR_TLS_DISABLED;
    /* Without these aws-c-s3 builds its own default-trust-store context. */
    config.tls_connection_options = r->tls ? &r->tls_options : NULL;
    r->s3_proxy_env.env_var_type = AWS_HPEV_DISABLE;
    r->s3_proxy_env.connection_type = AWS_HPCT_HTTP_LEGACY;
    config.proxy_ev_settings = &r->s3_proxy_env;
    config.proxy_options = s_proxy_connection_options(&r->proxy);
    config.signing_config = &r->signing;
    config.shutdown_callback = cb;
    config.shutdown_callback_user_data = data;
    s_record_client_snapshot(r, &config, o);
    r->client = aws_s3_client_new(r->allocator, &config);
    int error = aws_last_error();
    aws_retry_strategy_release(retry_strategy);
    if (r->client) return AWS_OP_SUCCESS;
    s_proxy_clean_up(&r->proxy);
    aws_raise_error(error);
    return ZAWS_CLIENT_FAILED_WITH_PROXY;
}
static void s_release_client(struct zaws_runtime *r) {
    aws_s3_client_release(r->client); r->client = NULL;
    s_proxy_clean_up(&r->proxy);
}
/* A zaws_http_pool: the one way the shim makes connections. A pool is aws-c-http's connection
 * manager for one server, with what its connections' setup borrows: the TLS options with the
 * server's name and the handshake callback, the tunnel's timed CONNECT, and the socket options.
 * A call takes its connection from a pool and gives it back as its stream completes; a call with
 * no pool of its caller's gets one of its own, which keeps no connection (`single_use`).
 *
 * The caller's reference and the manager's shutdown each hold the pool; the TLS options' callback
 * reads it for as long as the manager can make a connection. `lock` guards `idle`. */
struct zaws_http_pool {
    struct aws_allocator *allocator;
    struct aws_atomic_var refs;
    struct aws_http_connection_manager *manager;
    uint32_t max_connections;
    /* Closes each connection after its response instead of keeping it. */
    bool single_use;
    bool tls;
    struct aws_tls_connection_options tls_options;
    struct aws_http_proxy_strategy *tunnel_strategy;
    /* The failed handshake of the connection being made, which the manager reports as the
     * shutdown that ended it (s_pool_on_negotiated). One acquisition at a time reads it: the
     * caller sends on a pool one request at a time (crt::http enforces it), and a single-use pool
     * makes one connection. Cleared as each acquisition starts and taken by its outcome. */
    struct aws_atomic_var handshake_error;
    /* The connections given back to be reused, which are the ones to check before reuse; a
     * connection made for an acquisition is used unchecked, as urllib3 checks only the
     * connections its pool hands out. At most `max_connections`, the manager keeping no more. */
    struct aws_mutex lock;
    struct aws_http_connection **idle;
    size_t idle_count;
    /* Set by the manager's shutdown callback, which runs inside aws_http_connection_manager_new
     * when that fails late. */
    bool manager_done;
};
static void s_pool_unref(struct zaws_http_pool *pool) {
    if (!pool || aws_atomic_fetch_sub(&pool->refs, 1) != 1) return;
    if (pool->tls) aws_tls_connection_options_clean_up(&pool->tls_options);
    aws_http_proxy_strategy_release(pool->tunnel_strategy);
    aws_mutex_clean_up(&pool->lock);
    aws_mem_release(pool->allocator, pool->idle);
    aws_mem_release(pool->allocator, pool);
}
static void s_pool_on_manager_shutdown(void *data) {
    struct zaws_http_pool *pool = data;
    pool->manager_done = true;
    s_pool_unref(pool);
}
/* Runs on the connection's thread as the handshake ends, before the bootstrap shuts a failed
 * channel down with the failure's code. s2n's handler then holds the channel open for s2n's
 * blinding delay, ten to thirty seconds, unless the shutdown's code is AWS_IO_SOCKET_CLOSED
 * (aws-c-io's s2n channel handler). The CRT reports the failed setup only after that, and the
 * runtime's bootstrap stage waits for the channel, so neither the call's timeout nor the runtime's
 * release would bound a certificate that does not verify. A channel takes its first shutdown's
 * code, so this shuts it down first, with the code that is not delayed, and keeps the failure's
 * own for the acquisition that fails with it.
 *
 * What is given up is the delay's cover for how long this client took to fail a handshake. It
 * has no certificate of its own, and a handshake that failed carried no request. */
static void s_pool_on_negotiated(struct aws_channel_handler *handler, struct aws_channel_slot *slot, int error, void *data) {
    (void)handler;
    struct zaws_http_pool *pool = data;
    if (!error) return;
    aws_atomic_store_int(&pool->handshake_error, (size_t)error);
    aws_channel_shutdown(slot->channel, AWS_IO_SOCKET_CLOSED);
}
/* Through a tunnel, aws-c-http hands the server's handshake its own callback in place of the
 * pool's (proxy_connection.c, `s_aws_http_on_stream_complete_tunnel_proxy`), so a certificate that
 * does not verify would wait out s2n's blinding delay there. Its proxy system vtable, which starts
 * that handshake, is the one place to put the pool's hook back: for a tunnel of a pool's, the
 * handshake gets a callback that runs the pool's first and then aws-c-http's, with its own data.
 * The handler copies the options' callbacks as it is made, so the copy given it may go. Any other
 * tunnel, the S3 client's among them, starts its handshake as aws-c-http would.
 *
 * The negotiator holds what the callback needs, and lives as long as aws-c-http's proxy state,
 * whose callback reads that state too. The pool it names outlives its manager, which waits for
 * the connections it is making. Only where the proxy state is compiled in (ZAWS_PROXY_STATE),
 * and checked as s_tunnel_arm checks it; elsewhere a tunnelled handshake that fails still waits. */
#ifdef ZAWS_PROXY_STATE
static void s_tunnel_on_origin_negotiated(struct aws_channel_handler *handler, struct aws_channel_slot *slot, int error, void *data) {
    struct zaws_tunnel_negotiator *n = data;
    s_pool_on_negotiated(handler, slot, error, n->pool);
    n->on_origin_negotiated(handler, slot, error, n->origin_user_data);
}
static int s_tunnel_setup_client_tls(struct aws_channel_slot *right_of_slot, struct aws_tls_connection_options *tls_options) {
    struct aws_http_proxy_user_data *ud = tls_options->user_data;
    struct aws_http_proxy_negotiator *negotiator = ud ? ud->proxy_negotiator : NULL;
    if (!negotiator || negotiator->strategy_vtable.tunnelling_vtable != &s_tunnel_negotiator_vtable) {
        return aws_channel_setup_client_tls(right_of_slot, tls_options);
    }
    struct zaws_tunnel_negotiator *n = negotiator->impl;
    if (!n->pool || ud->allocator != n->allocator || ud->state != AWS_PBS_TLS_NEGOTIATION || !tls_options->on_negotiation_result) {
        return aws_channel_setup_client_tls(right_of_slot, tls_options);
    }
    n->on_origin_negotiated = tls_options->on_negotiation_result;
    n->origin_user_data = tls_options->user_data;
    struct aws_tls_connection_options hooked = *tls_options;
    hooked.on_negotiation_result = s_tunnel_on_origin_negotiated;
    hooked.user_data = n;
    return aws_channel_setup_client_tls(right_of_slot, &hooked);
}
static struct aws_http_proxy_system_vtable s_tunnel_proxy_system = { .aws_channel_setup_client_tls = s_tunnel_setup_client_tls };
static void s_tunnel_install_proxy_system(void *data) {
    (void)data;
    aws_http_proxy_system_set_vtable(&s_tunnel_proxy_system);
}
#endif
/* Installs the hook above once, before the first pool tunnel connects. */
static void s_tunnel_hook_origin_tls(void) {
#ifdef ZAWS_PROXY_STATE
    static aws_thread_once once = AWS_THREAD_ONCE_STATIC_INIT;
    aws_thread_call_once(&once, s_tunnel_install_proxy_system, NULL);
#endif
}
/* The runtime's trust and peer verification, for a server named as the pool's host. The CRT's
 * handshake timer (`timeout_ms`, ten seconds when it is zero) gets the connect's own bound: a
 * handshake, like a connect, has no handle to cancel it by. */
static int s_pool_init_tls(struct zaws_http_pool *pool, struct zaws_runtime *r, const struct zaws_http_pool_options *o) {
    if (!r->tls) return aws_raise_error(AWS_ERROR_INVALID_STATE);
    if (aws_tls_connection_options_copy(&pool->tls_options, &r->tls_options)) return AWS_OP_ERR;
    pool->tls = true;
    pool->tls_options.timeout_ms = o->connect_timeout_ms;
    pool->tls_options.on_negotiation_result = s_pool_on_negotiated;
    pool->tls_options.user_data = pool;
    return aws_tls_connection_options_set_server_name(&pool->tls_options, pool->allocator, &o->host);
}
/* Connects on the runtime's bootstrap, in plaintext or with TLS, directly or through the tunnel.
 * The environment's proxies are never read: a caller with a forwarding proxy connects to it and
 * sends an absolute target. Keepalive's zero interval and timeout leave the system's timings:
 * SO_KEEPALIVE alone. The manager copies the options it is given. */
static struct zaws_http_pool *s_pool_new(struct zaws_runtime *r, const struct zaws_http_pool_options *o, bool single_use) {
    struct aws_allocator *allocator = rust_crt_allocator();
    if (!o->max_connections) {
        aws_raise_error(AWS_ERROR_INVALID_ARGUMENT);
        return NULL;
    }
    struct zaws_http_pool *pool = aws_mem_calloc(allocator, 1, sizeof(*pool));
    if (!pool) return NULL;
    pool->allocator = allocator;
    pool->max_connections = o->max_connections;
    pool->single_use = single_use;
    aws_atomic_init_int(&pool->refs, 1);
    aws_atomic_init_int(&pool->handshake_error, 0);
    pool->idle = aws_mem_calloc(allocator, o->max_connections, sizeof(pool->idle[0]));
    if (!pool->idle || aws_mutex_init(&pool->lock)) {
        aws_mem_release(allocator, pool->idle);
        aws_mem_release(allocator, pool);
        return NULL;
    }
    if (o->tls && s_pool_init_tls(pool, r, o)) goto fail;
    struct aws_http_proxy_options tunnel = { .connection_type = AWS_HPCT_HTTP_TUNNEL, .host = o->tunnel_host, .port = o->tunnel_port };
    if (o->tunnel_host.len) {
        /* The proxy answers CONNECT within the connect's own bound. */
        pool->tunnel_strategy = s_tunnel_strategy_new(allocator, NULL, o->connect_timeout_ms, pool->tls ? pool : NULL);
        if (!pool->tunnel_strategy) goto fail;
        s_tunnel_hook_origin_tls();
        tunnel.proxy_strategy = pool->tunnel_strategy;
    }
    struct aws_socket_options socket = { .type = AWS_SOCKET_STREAM, .domain = AWS_SOCKET_IPV4, .connect_timeout_ms = o->connect_timeout_ms, .keepalive = o->keep_alive };
    struct proxy_env_var_settings proxy = { .env_var_type = AWS_HPEV_DISABLE };
    struct aws_http_connection_manager_options options = {
        .bootstrap = r->bootstrap, .socket_options = &socket,
        .tls_connection_options = pool->tls ? &pool->tls_options : NULL,
        .host = o->host, .port = o->port,
        .proxy_options = o->tunnel_host.len ? &tunnel : NULL, .proxy_ev_settings = &proxy,
        .max_connections = o->max_connections,
        /* Each call opens its body's window, itself or as the body arrives (zaws_http_options). */
        .enable_read_back_pressure = true, .initial_window_size = ZAWS_HTTP_WINDOW,
        .shutdown_complete_user_data = pool, .shutdown_complete_callback = s_pool_on_manager_shutdown,
    };
    aws_atomic_fetch_add(&pool->refs, 1);
    pool->manager = aws_http_connection_manager_new(allocator, &options);
    if (pool->manager) return pool;
    int error = aws_last_error();
    if (!pool->manager_done) s_pool_unref(pool);
    s_pool_unref(pool);
    aws_raise_error(error);
    return NULL;
fail:
    s_pool_unref(pool);
    return NULL;
}
struct zaws_http_pool *zaws_http_pool_new(struct zaws_runtime *r, const struct zaws_http_pool_options *o) {
    return s_pool_new(r, o, false);
}
void zaws_http_pool_release(struct zaws_http_pool *pool) {
    if (!pool) return;
    aws_http_connection_manager_release(pool->manager);
    s_pool_unref(pool);
}
/* Records `connection` as given back idle, the oldest record giving way to it when full. */
static void s_pool_mark_idle(struct zaws_http_pool *pool, struct aws_http_connection *connection) {
    aws_mutex_lock(&pool->lock);
    if (pool->idle_count == pool->max_connections) {
        memmove(pool->idle, pool->idle + 1, (pool->idle_count - 1) * sizeof(pool->idle[0]));
        pool->idle_count--;
    }
    pool->idle[pool->idle_count++] = connection;
    aws_mutex_unlock(&pool->lock);
}
/* Whether `connection` was given back idle, forgetting it: it is the caller's now. A record left
 * by an idle connection the manager closed and freed can name a new one at the same address, which
 * is then checked as an idle one would be. */
static bool s_pool_take_idle(struct zaws_http_pool *pool, struct aws_http_connection *connection) {
    bool found = false;
    aws_mutex_lock(&pool->lock);
    for (size_t i = 0; i < pool->idle_count; i++) {
        if (pool->idle[i] != connection) continue;
        memmove(pool->idle + i, pool->idle + i + 1, (pool->idle_count - i - 1) * sizeof(pool->idle[0]));
        pool->idle_count--;
        found = true;
        break;
    }
    aws_mutex_unlock(&pool->lock);
    return found;
}
/* Whether `connection`, idle in a pool, is no longer fit to carry a request: it is closing, or its
 * socket is readable with nothing asked of it, which is the server's close (urllib3's
 * is_connection_dropped, a zero-timeout poll for read). Runs on the connection's own thread, the
 * one that reads the socket, so the poll sees whatever arrived that the connection has not yet
 * acted on. Where the socket is not a file descriptor, only the first holds. */
static bool s_connection_dropped(struct aws_http_connection *connection) {
    if (!aws_http_connection_new_requests_allowed(connection)) return true;
#if defined(_WIN32) || defined(AWS_USE_APPLE_NETWORK_FRAMEWORK)
    return false;
#else
    struct aws_channel_slot *slot = aws_channel_get_first_slot(aws_http_connection_get_channel(connection));
    if (!slot || !slot->handler) return true;
    const struct aws_socket *socket = aws_socket_handler_get_socket(slot->handler);
    if (!socket || socket->io_handle.data.fd < 0) return true;
    struct pollfd fd = { .fd = socket->io_handle.data.fd, .events = POLLIN };
    return poll(&fd, 1, 0) != 0;
#endif
}

/* Whether a response said `HTTP/1.0`, which aws-c-http parses and keeps none of (h1_decoder.c),
 * while `http.client` closes the connection after such a response unless it asks to persist
 * (HTTPResponse._check_close). A pass-through handler just left of the connection's HTTP handler
 * reads the version off the status line of each response's final head, the heads of informational
 * (1xx) responses skipped as aws-c-http skips them, and passes every byte on untouched.
 *
 * It is put in on a connection's first request, on the connection's own thread (the manager hands
 * connections over there), and re-armed before each request, which is sent on that thread too, so
 * no byte of the response is read before it is armed. Its read window starts as the HTTP slot's
 * own and takes every increment the HTTP handler grants (the channel's window update walks from
 * the right), and every byte it passes on comes off both, so it never lets in more than the HTTP
 * handler would and grants upstream nothing of its own. The channel frees it with the connection. */
enum zaws_head_state { ZAWS_HEAD_OFF, ZAWS_HEAD_READING, ZAWS_HEAD_DONE };
struct zaws_head_sniffer {
    struct aws_channel_handler handler;
    enum zaws_head_state state;
    /* The head's first bytes, "HTTP/1.x NNN", and its last four, to find the blank line. */
    uint8_t start[12];
    size_t start_len;
    uint32_t tail;
    bool http_1_0;
};
static void s_head_sniff(struct zaws_head_sniffer *s, struct aws_byte_cursor data) {
    for (size_t i = 0; i < data.len && s->state == ZAWS_HEAD_READING; i++) {
        if (s->start_len < sizeof(s->start)) s->start[s->start_len++] = data.ptr[i];
        s->tail = (s->tail << 8) | data.ptr[i];
        if (s->tail != 0x0d0a0d0a) continue;
        if (s->start_len > 9 && s->start[9] == '1') {
            s->start_len = 0;
            s->tail = 0;
            continue;
        }
        s->http_1_0 = s->start_len >= 8 && !memcmp(s->start, "HTTP/1.0", 8);
        s->state = ZAWS_HEAD_DONE;
    }
}
static int s_head_on_read(struct aws_channel_handler *handler, struct aws_channel_slot *slot, struct aws_io_message *message) {
    s_head_sniff(handler->impl, aws_byte_cursor_from_buf(&message->message_data));
    return aws_channel_slot_send_message(slot, message, AWS_CHANNEL_DIR_READ);
}
static int s_head_on_write(struct aws_channel_handler *handler, struct aws_channel_slot *slot, struct aws_io_message *message) {
    (void)handler;
    return aws_channel_slot_send_message(slot, message, AWS_CHANNEL_DIR_WRITE);
}
static int s_head_on_window(struct aws_channel_handler *handler, struct aws_channel_slot *slot, size_t size) {
    (void)handler;
    return aws_channel_slot_increment_read_window(slot, size);
}
static int s_head_on_shutdown(struct aws_channel_handler *handler, struct aws_channel_slot *slot, enum aws_channel_direction dir, int error, bool free_scarce_resources_immediately) {
    (void)handler;
    return aws_channel_slot_on_handler_shutdown_complete(slot, dir, error, free_scarce_resources_immediately);
}
/* None of its own: s_head_sniffer_arm gives it the HTTP slot's. */
static size_t s_head_window(struct aws_channel_handler *handler) {
    (void)handler;
    return 0;
}
static size_t s_head_overhead(struct aws_channel_handler *handler) {
    (void)handler;
    return 0;
}
static void s_head_destroy(struct aws_channel_handler *handler) {
    aws_mem_release(handler->alloc, handler->impl);
}
static struct aws_channel_handler_vtable s_head_sniffer_vtable = {
    .process_read_message = s_head_on_read, .process_write_message = s_head_on_write,
    .increment_read_window = s_head_on_window, .shutdown = s_head_on_shutdown,
    .initial_window_size = s_head_window, .message_overhead = s_head_overhead, .destroy = s_head_destroy,
};
/* The connection's sniffer, put in if it has none, armed for the next response; NULL if it could
 * not be put in, when the connection is kept as aws-c-http would keep it. */
static struct zaws_head_sniffer *s_head_sniffer_arm(struct aws_http_connection *connection) {
    struct aws_channel *channel = aws_http_connection_get_channel(connection);
    struct aws_channel_slot *http = channel ? aws_channel_get_first_slot(channel) : NULL;
    while (http && http->adj_right) http = http->adj_right;
    if (!http || !http->adj_left || !aws_channel_thread_is_callers_thread(channel)) return NULL;
    struct aws_channel_handler *left = http->adj_left->handler;
    struct zaws_head_sniffer *s = left && left->vtable == &s_head_sniffer_vtable ? left->impl : NULL;
    if (!s) {
        struct aws_allocator *allocator = rust_crt_allocator();
        s = aws_mem_calloc(allocator, 1, sizeof(*s));
        struct aws_channel_slot *slot = s ? aws_channel_slot_new(channel) : NULL;
        if (!slot) {
            aws_mem_release(allocator, s);
            return NULL;
        }
        s->handler = (struct aws_channel_handler){ .vtable = &s_head_sniffer_vtable, .alloc = allocator, .impl = s };
        aws_channel_slot_insert_left(http, slot);
        aws_channel_slot_set_handler(slot, &s->handler);
        slot->window_size = http->window_size;
    }
    s->state = ZAWS_HEAD_READING;
    s->start_len = 0;
    s->tail = 0;
    s->http_1_0 = false;
    return s;
}
/* `http.client`'s test that an HTTP/1.0 response persists, on the first header of each name, as
 * `Message.get` reads it: a `Keep-Alive` with a value, or `keep-alive` in `Connection` or in
 * `Proxy-Connection`, compared without case. */
static bool s_contains_keep_alive(struct aws_byte_cursor value) {
    struct aws_byte_cursor token = aws_byte_cursor_from_c_str("keep-alive");
    for (size_t i = 0; i + token.len <= value.len; i++) {
        struct aws_byte_cursor at = { .ptr = value.ptr + i, .len = token.len };
        if (aws_byte_cursor_eq_ignore_case(&at, &token)) return true;
    }
    return false;
}
enum { ZAWS_SEEN_KEEP_ALIVE = 1, ZAWS_SEEN_CONNECTION = 2, ZAWS_SEEN_PROXY_CONNECTION = 4 };
static bool s_header_persists(unsigned *seen, const struct aws_http_header *header) {
    static const char *names[] = { "keep-alive", "connection", "proxy-connection" };
    for (unsigned i = 0; i < AWS_ARRAY_SIZE(names); i++) {
        if (!aws_byte_cursor_eq_c_str_ignore_case(&header->name, names[i]) || (*seen & (1u << i))) continue;
        *seen |= 1u << i;
        return i == 0 ? header->value.len > 0 : s_contains_keep_alive(header->value);
    }
    return false;
}

/* One zaws_http_request, from signing to its stream's completion. The caller and the CRT each hold
 * a reference. `lock` guards `connection` and `cancelled`, which zaws_http_cancel reads on the
 * caller's thread while the CRT's threads write them. */
struct zaws_http_call {
    struct aws_atomic_var refs;
    struct aws_allocator *allocator;
    struct zaws_runtime *runtime;
    struct aws_http_message *message;
    /* The copy of the body the message's stream reads, released after the message. */
    struct aws_byte_buf body;
    struct aws_signable *signable;
    /* The pool the connection comes from and goes back to, held for the call. The runtime's
     * bootstrap stage waits for the pool's connections. */
    struct zaws_http_pool *pool;
    /* How many hand-overs failed because the connection closed first. */
    uint32_t retakes;
    struct aws_mutex lock;
    /* The connection the pool handed over, until the stream completes or fails to start. */
    struct aws_http_connection *connection;
    /* The stream in flight, from before its activation until it completes. */
    struct aws_http_stream *stream;
    bool cancelled, manual_window;
    /* The connection's sniffer, NULL when it has none; the response's persistence headers seen,
     * and whether one asked to persist; and whether the response ends its connection. */
    struct zaws_head_sniffer *sniffer;
    unsigned persistence_seen;
    bool persists, closes;
    zaws_http_event_fn *event;
    zaws_http_finish_fn *finish;
    void *data;
    int error, status;
};
void zaws_http_release(struct zaws_http_call *call) {
    if (!call || aws_atomic_fetch_sub(&call->refs, 1) != 1) return;
    aws_signable_destroy(call->signable);
    aws_http_message_release(call->message);
    aws_byte_buf_clean_up(&call->body);
    if (call->pool) zaws_http_pool_release(call->pool);
    aws_mutex_clean_up(&call->lock);
    aws_mem_release(call->allocator, call);
}
static void s_http_call_finish(struct zaws_http_call *call) {
    call->finish(call->error, call->status, call->data);
    zaws_http_release(call);
}
/* Gives the connection back to its pool, once, then finishes the call. It goes back to be reused
 * only when the response was read whole and the pool keeps connections; otherwise it is closed
 * first, and the manager drops it. */
static void s_http_release_connection(struct zaws_http_call *call) {
    aws_mutex_lock(&call->lock);
    struct aws_http_connection *connection = call->connection;
    call->connection = NULL;
    bool reusable = !call->error && !call->cancelled && !call->closes && !call->pool->single_use;
    aws_mutex_unlock(&call->lock);
    if (connection) {
        if (reusable) {
            s_pool_mark_idle(call->pool, connection);
        } else {
            aws_http_connection_close(connection);
        }
        aws_http_connection_manager_release_connection(call->pool->manager, connection);
    }
    s_http_call_finish(call);
}
void zaws_http_cancel(struct zaws_http_call *call) {
    aws_mutex_lock(&call->lock);
    call->cancelled = true;
    /* Safe from any thread while the reference is held, which the lock ensures. */
    if (call->connection) aws_http_connection_close(call->connection);
    aws_mutex_unlock(&call->lock);
}
/* Reports each header of the final response, in order and as received, and an informational
 * response's block, or an empty one, as one event without a header. */
static int s_http_on_headers(struct aws_http_stream *stream, enum aws_http_header_block block, const struct aws_http_header *headers, size_t count, void *data) {
    (void)stream;
    struct zaws_http_call *call = data;
    if (block != AWS_HTTP_HEADER_BLOCK_MAIN || !count) {
        call->event(ZAWS_HTTP_HEADERS, 0, NULL, (struct aws_byte_cursor){0}, call->data);
        return AWS_OP_SUCCESS;
    }
    for (size_t i = 0; i < count; i++) {
        if (s_header_persists(&call->persistence_seen, &headers[i])) call->persists = true;
        struct zaws_header header = { .name = headers[i].name, .value = headers[i].value };
        call->event(ZAWS_HTTP_HEADERS, 0, &header, (struct aws_byte_cursor){0}, call->data);
    }
    return AWS_OP_SUCCESS;
}
/* Reports the final response's status once its headers ended, before its body. */
static int s_http_on_header_block_done(struct aws_http_stream *stream, enum aws_http_header_block block, void *data) {
    struct zaws_http_call *call = data;
    int status = 0;
    if (block != AWS_HTTP_HEADER_BLOCK_MAIN) return AWS_OP_SUCCESS;
    if (aws_http_stream_get_incoming_response_status(stream, &status)) return AWS_OP_ERR;
    call->event(ZAWS_HTTP_STATUS, status, NULL, (struct aws_byte_cursor){0}, call->data);
    return AWS_OP_SUCCESS;
}
static int s_http_on_body(struct aws_http_stream *stream, const struct aws_byte_cursor *body, void *data) {
    struct zaws_http_call *call = data;
    call->event(ZAWS_HTTP_BODY, 0, NULL, *body, call->data);
    /* On the connection's thread, where the stream is live. */
    if (!call->manual_window) aws_http_stream_update_window(stream, body->len);
    return AWS_OP_SUCCESS;
}
void zaws_http_open_window(struct zaws_http_call *call, size_t size) {
    /* The lock keeps the stream from completing, and being released, meanwhile. */
    aws_mutex_lock(&call->lock);
    if (call->stream) aws_http_stream_update_window(call->stream, size);
    aws_mutex_unlock(&call->lock);
}
static void s_http_on_stream_complete(struct aws_http_stream *stream, int error, void *data) {
    struct zaws_http_call *call = data;
    aws_mutex_lock(&call->lock);
    call->stream = NULL;
    aws_mutex_unlock(&call->lock);
    call->error = error;
    if (!error && aws_http_stream_get_incoming_response_status(stream, &call->status)) call->error = aws_last_error();
    /* Runs on the connection's thread, which the sniffer reads on. */
    struct zaws_head_sniffer *s = call->sniffer;
    call->closes = s && s->state == ZAWS_HEAD_DONE && s->http_1_0 && !call->persists;
    aws_http_stream_release(stream);
    s_http_release_connection(call);
}
/* Sends the call's request on the connection it holds. */
static void s_http_send(struct zaws_http_call *call, struct aws_http_connection *connection) {
    struct aws_http_make_request_options options = {
        .self_size = sizeof(options), .request = call->message, .user_data = call,
        .on_response_headers = s_http_on_headers, .on_response_body = s_http_on_body,
        .on_response_header_block_done = s_http_on_header_block_done,
        .on_complete = s_http_on_stream_complete,
    };
    call->sniffer = s_head_sniffer_arm(connection);
    call->persistence_seen = 0;
    call->persists = false;
    struct aws_http_stream *stream = aws_http_connection_make_request(connection, &options);
    aws_mutex_lock(&call->lock);
    call->stream = stream;
    aws_mutex_unlock(&call->lock);
    if (!stream || aws_http_stream_activate(stream)) {
        /* aws-c-http refused the request itself, a header value it will not send among others. */
        call->error = aws_last_error();
        aws_mutex_lock(&call->lock);
        call->stream = NULL;
        aws_mutex_unlock(&call->lock);
        aws_http_stream_release(stream);
        s_http_release_connection(call);
        return;
    }
    /* Reported on this connection's own thread, so before anything of the response. */
    call->event(ZAWS_HTTP_CONNECTED, 0, NULL, (struct aws_byte_cursor){0}, call->data);
}
/* Holds `connection` for the call, or gives it up at once if the call was cancelled. */
static bool s_http_hold(struct zaws_http_call *call, struct aws_http_connection *connection) {
    aws_mutex_lock(&call->lock);
    call->connection = connection;
    bool cancelled = call->cancelled;
    aws_mutex_unlock(&call->lock);
    if (!cancelled) return true;
    call->error = AWS_ERROR_HTTP_STREAM_CANCELLED;
    s_http_release_connection(call);
    return false;
}
static void s_http_acquire(struct zaws_http_call *call);
/* A connection the pool handed over, or its failure to hand one over. The manager hands each over
 * on the connection's own thread, and fails the hand-over with AWS_ERROR_HTTP_CONNECTION_CLOSED
 * when the connection closed first. A connection given back idle that the server dropped meanwhile
 * is put back closed and another taken, or opened, without an error; so is a hand-over that failed
 * that way, at most `max_connections` times, past which the failure is the call's. A connection
 * made for this acquisition is used as it is. */
static void s_http_on_acquired(struct aws_http_connection *connection, int error, void *data) {
    struct zaws_http_call *call = data;
    struct zaws_http_pool *pool = call->pool;
    int handshake = (int)aws_atomic_exchange_int(&pool->handshake_error, 0);
    if (!connection) {
        if (error == AWS_ERROR_HTTP_CONNECTION_CLOSED && call->retakes++ < pool->max_connections) {
            s_http_acquire(call);
            return;
        }
        call->error = handshake ? handshake : error;
        s_http_call_finish(call);
        return;
    }
    bool was_idle = s_pool_take_idle(pool, connection);
    if (!s_http_hold(call, connection)) return;
    if (was_idle && s_connection_dropped(connection)) {
        aws_mutex_lock(&call->lock);
        call->connection = NULL;
        aws_mutex_unlock(&call->lock);
        aws_http_connection_close(connection);
        aws_http_connection_manager_release_connection(pool->manager, connection);
        s_http_acquire(call);
        return;
    }
    s_http_send(call, connection);
}
static void s_http_acquire(struct zaws_http_call *call) {
    aws_atomic_store_int(&call->pool->handshake_error, 0);
    aws_http_connection_manager_acquire_connection(call->pool->manager, s_http_on_acquired, call);
}
/* Runs on the thread that answered the credentials query: the caller's for an answer during the
 * delegate's call, else the delegate's own. */
static void s_http_on_signed(struct aws_signing_result *result, int error, void *data) {
    struct zaws_http_call *call = data;
    if (error || aws_apply_signing_result_to_http_request(call->message, call->allocator, result)) {
        call->error = error ? error : aws_last_error();
        s_http_call_finish(call);
        return;
    }
    s_http_acquire(call);
}
/* Attaches the request's body to the message as a stream that reads the caller's bytes in place. */
static int s_message_body_stream(struct aws_http_message *message, struct aws_byte_cursor body) {
    if (!body.len) return AWS_OP_SUCCESS;
    struct aws_input_stream *stream = aws_input_stream_new_from_cursor(rust_crt_allocator(), &body);
    if (!stream) return AWS_OP_ERR;
    aws_http_message_set_body_stream(message, stream);
    aws_input_stream_release(stream);
    return AWS_OP_SUCCESS;
}
static int s_http_init_message(struct zaws_http_call *call, const struct zaws_http_options *o) {
    call->message = aws_http_message_new_request(call->allocator);
    if (!call->message) return AWS_OP_ERR;
    if (aws_http_message_set_request_method(call->message, o->method) || aws_http_message_set_request_path(call->message, o->target)) return AWS_OP_ERR;
    for (size_t i = 0; i < o->header_count; i++) {
        struct aws_http_header header = { .name = o->headers[i].name, .value = o->headers[i].value };
        if (aws_http_message_add_header(call->message, header)) return AWS_OP_ERR;
    }
    if (!o->body.len) return AWS_OP_SUCCESS;
    /* A copy, which outlives the message: the caller may stop waiting while the CRT still sends. */
    if (aws_byte_buf_init_copy_from_cursor(&call->body, call->allocator, o->body)) return AWS_OP_ERR;
    return s_message_body_stream(call->message, aws_byte_cursor_from_buf(&call->body));
}
/* The call's pool: its caller's, held, or one of its own that keeps no connection. */
static int s_http_init_pool(struct zaws_http_call *call, const struct zaws_http_options *o) {
    if (o->pool) {
        call->pool = o->pool;
        aws_atomic_fetch_add(&o->pool->refs, 1);
        aws_http_connection_manager_acquire(o->pool->manager);
        return AWS_OP_SUCCESS;
    }
    struct zaws_http_pool_options options = {
        .host = o->host, .tunnel_host = o->tunnel_host, .port = o->port, .tunnel_port = o->tunnel_port,
        .connect_timeout_ms = o->connect_timeout_ms, .max_connections = 1, .tls = o->tls, .keep_alive = o->keep_alive,
    };
    call->pool = s_pool_new(call->runtime, &options, true);
    return call->pool ? AWS_OP_SUCCESS : AWS_OP_ERR;
}
/* Signs the request with SigV4 for `service` in `region`, through the provider the runtime's
 * credentials stage built or with its anonymous credentials, then takes a connection. The signer
 * copies the region and the service before it returns. */
static int s_http_sign(struct zaws_http_call *call, const struct zaws_http_options *o) {
    struct zaws_runtime *r = call->runtime;
    call->signable = aws_signable_new_http_request(call->allocator, call->message);
    if (!call->signable) return AWS_OP_ERR;
    struct aws_signing_config_aws config = {
        .config_type = AWS_SIGNING_CONFIG_AWS, .algorithm = AWS_SIGNING_ALGORITHM_V4,
        .signature_type = AWS_ST_HTTP_REQUEST_HEADERS, .region = o->region, .service = o->service,
        .signed_body_header = AWS_SBHT_X_AMZ_CONTENT_SHA256,
        .credentials = r->anonymous, .credentials_provider = r->credentials,
    };
    aws_date_time_init_now(&config.date);
    return aws_sign_request_aws(call->allocator, call->signable, (struct aws_signing_config_base *)&config, s_http_on_signed, call);
}
struct zaws_http_call *zaws_http_request(struct zaws_runtime *r, const struct zaws_http_options *o, zaws_http_event_fn *event, zaws_http_finish_fn *finish, void *data) {
    struct aws_allocator *allocator = rust_crt_allocator();
    struct zaws_http_call *call = aws_mem_calloc(allocator, 1, sizeof(*call));
    if (!call) return NULL;
    /* One reference is the caller's and one the CRT's, which `finish` gives up. */
    aws_atomic_init_int(&call->refs, 2);
    call->allocator = allocator; call->runtime = r;
    call->event = event; call->finish = finish; call->data = data;
    call->manual_window = o->manual_window;
    if (aws_mutex_init(&call->lock)) { aws_mem_release(allocator, call); return NULL; }
    if (s_http_init_message(call, o) || s_http_init_pool(call, o)) goto fail;
    if (o->service.len) {
        if (s_http_sign(call, o)) goto fail;
    } else {
        s_http_acquire(call);
    }
    return call;
fail:
    /* Nothing started, so no callback holds the second reference. */
    aws_atomic_store_int(&call->refs, 1);
    zaws_http_release(call);
    return NULL;
}
int zaws_runtime_start_stage(struct zaws_runtime *r, enum zaws_runtime_stage stage, const struct zaws_runtime_options *o, aws_simple_completion_callback *cb, void *data) {
    switch (stage) {
    case ZAWS_STAGE_ENDPOINT: return s_initialize_endpoint(r, o);
    case ZAWS_STAGE_REGION: return s_allocate_region(r, o);
    case ZAWS_STAGE_EVENT_LOOP: return s_create_event_loop(r, o, cb, data);
    case ZAWS_STAGE_RESOLVER: return s_create_resolver(r, cb, data);
    case ZAWS_STAGE_BOOTSTRAP: return s_create_bootstrap(r, cb, data);
    case ZAWS_STAGE_TLS: return s_create_tls_context(r, o);
    case ZAWS_STAGE_CREDENTIALS: return s_create_credentials(r, o, cb, data);
    case ZAWS_STAGE_CLIENT: return s_create_client(r, o, cb, data);
    }
    return aws_raise_error(AWS_ERROR_INVALID_ARGUMENT);
}
void zaws_runtime_release_stage(struct zaws_runtime *r, enum zaws_runtime_stage stage) {
    switch (stage) {
    case ZAWS_STAGE_CLIENT: s_release_client(r); break;
    case ZAWS_STAGE_CREDENTIALS: s_release_credentials(r); break;
    case ZAWS_STAGE_TLS: s_release_tls_context(r); break;
    case ZAWS_STAGE_BOOTSTRAP: s_release_bootstrap(r); break;
    case ZAWS_STAGE_RESOLVER: s_release_resolver(r); break;
    case ZAWS_STAGE_EVENT_LOOP: s_release_event_loop(r); break;
    case ZAWS_STAGE_REGION: s_free_region(r); break;
    case ZAWS_STAGE_ENDPOINT: s_release_endpoint(r); break;
    }
}
void zaws_runtime_destroy(struct zaws_runtime *r) { aws_mem_release(r->allocator, r); }
void zaws_runtime_snapshot(struct zaws_runtime *r, struct zaws_runtime_snapshot *out) { *out = r->snapshot; }
void zaws_credentials_snapshot(struct zaws_runtime *r, struct zaws_credentials_snapshot *out) { *out = r->credentials_snapshot; }
void zaws_runtime_signing_snapshot(struct zaws_runtime *r, struct zaws_signing_snapshot *out) {
    *out = (struct zaws_signing_snapshot) {
        .region = r->signing.region, .service = r->signing.service, .body = r->signing.signed_body_value,
        .validation = aws_validate_aws_signing_config_aws(&r->signing),
        .chain = r->credentials != NULL, .provider = r->signing.credentials_provider != NULL,
        .anonymous = r->anonymous != NULL && aws_credentials_is_anonymous(r->anonymous),
        .same_credentials = r->anonymous != NULL && r->signing.credentials == r->anonymous,
    };
}

struct aws_http_message *zaws_message_new(struct aws_byte_cursor host, struct aws_byte_cursor path, struct aws_byte_cursor method, const uint64_t *length, struct aws_byte_cursor content_type, bool conditional, struct aws_byte_cursor if_match, struct aws_byte_cursor request_payer, const struct zaws_header *extra, size_t extra_count, struct aws_byte_cursor user_agent) {
    struct aws_http_message *message = aws_http_message_new_request(rust_crt_allocator());
    if (!message) return NULL;
    struct aws_http_header headers[8] = {
        {.name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("Host"), .value = host},
        {.name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("accept"), .value = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("*/*")},
    };
    size_t count = 2;
    char length_text[21];
    if (length) {
        snprintf(length_text, sizeof(length_text), "%llu", (unsigned long long)*length);
        headers[count++] = (struct aws_http_header){ .name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("content-length"), .value = aws_byte_cursor_from_c_str(length_text) };
    }
    if (content_type.len) headers[count++] = (struct aws_http_header){ .name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("Content-Type"), .value = content_type };
    if (conditional) headers[count++] = (struct aws_http_header){ .name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("If-None-Match"), .value = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("*") };
    if (if_match.len) headers[count++] = (struct aws_http_header){ .name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("If-Match"), .value = if_match };
    if (request_payer.len) headers[count++] = (struct aws_http_header){ .name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("x-amz-request-payer"), .value = request_payer };
    for (size_t i = 0; i < count; i++) if (aws_http_message_add_header(message, headers[i])) goto fail;
    for (size_t i = 0; i < extra_count; i++) {
        struct aws_http_header header = { .name = extra[i].name, .value = extra[i].value };
        if (aws_http_message_add_header(message, header)) goto fail;
    }
    struct aws_http_header agent = { .name = AWS_BYTE_CUR_INIT_FROM_STRING_LITERAL("user-agent"), .value = user_agent };
    if (aws_http_message_add_header(message, agent)) goto fail;
    if (aws_http_message_set_request_method(message, method) || aws_http_message_set_request_path(message, path)) goto fail;
    return message;
fail: aws_http_message_release(message); return NULL;
}
int zaws_message_field(const struct aws_http_message *m, unsigned index, struct aws_byte_cursor *name, struct aws_byte_cursor *value) {
    if (index == 0) return aws_http_message_get_request_method(m, value);
    if (index == 1) return aws_http_message_get_request_path(m, value);
    struct aws_http_header h;
    int rc = aws_http_message_get_header(m, &h, index - 2);
    if (!rc) { *name = h.name; *value = h.value; }
    return rc;
}
int zaws_parse_http_date(struct aws_byte_cursor value, int64_t *out) {
    struct aws_date_time date;
    if (!value.len || aws_date_time_init_from_str_cursor(&date, &value, AWS_DATE_FORMAT_RFC822)) return AWS_OP_ERR;
    *out = date.timestamp; return AWS_OP_SUCCESS;
}
int zaws_parse_date(struct aws_byte_cursor value, struct zaws_date *out) {
    struct aws_date_time date;
    if (aws_date_time_init_from_str_cursor(&date, &value, AWS_DATE_FORMAT_AUTO_DETECT)) return AWS_OP_ERR;
    out->fields[0] = aws_date_time_year(&date, true);
    out->fields[1] = aws_date_time_month(&date, true) + 1;
    out->fields[2] = aws_date_time_month_day(&date, true);
    out->fields[3] = aws_date_time_hour(&date, true);
    out->fields[4] = aws_date_time_minute(&date, true);
    out->fields[5] = aws_date_time_second(&date, true);
    out->epoch_seconds = date.timestamp;
    return AWS_OP_SUCCESS;
}
int zaws_xml_parse(struct aws_byte_cursor body, aws_xml_parser_on_node_encountered_fn *root, void *data) {
    struct aws_xml_parser_options options = { .doc = body, .max_depth = 16, .on_root_encountered = root, .user_data = data };
    return aws_xml_parse(rust_crt_allocator(), &options);
}
int zaws_xml_unescape(struct aws_byte_cursor text, uint8_t *out, size_t *out_len) {
    struct aws_byte_buf decoded;
    if (aws_byte_buf_init(&decoded, rust_crt_allocator(), text.len)) return AWS_OP_ERR;
    int rc = aws_byte_buf_append_unescaped_xml(rust_crt_allocator(), text, &decoded);
    if (!rc && decoded.len > text.len) rc = aws_raise_error(AWS_ERROR_INVALID_STATE);
    if (!rc) {
        if (decoded.len) memcpy(out, decoded.buffer, decoded.len);
        *out_len = decoded.len;
    }
    aws_byte_buf_clean_up(&decoded);
    return rc;
}
int zaws_listing_error(unsigned kind) {
    switch (kind) {
        case 0: return AWS_ERROR_INVALID_XML;
        case 1: return AWS_ERROR_MALFORMED_INPUT_STRING;
        case 2: return AWS_ERROR_S3_EXCEEDS_MEMORY_LIMIT;
        default: return AWS_ERROR_INVALID_ARGUMENT;
    }
}

struct request_state {
    struct aws_allocator *allocator;
    struct aws_http_message *message;
    zaws_headers_fn *headers;
    zaws_body_fn *body;
    zaws_finish_fn *finish;
    zaws_progress_fn *progress;
    struct aws_s3_checksum_config checksum;
    zaws_telemetry_fn *telemetry;
    aws_simple_completion_callback *shutdown;
    void *data;
};
static void s_request_free(struct request_state *r) {
    aws_http_message_release(r->message);
    aws_mem_release(r->allocator, r);
}
static bool s_region_header(const struct aws_http_headers *h, struct aws_byte_cursor *value) {
    return h && aws_http_headers_get(h, aws_byte_cursor_from_c_str("x-amz-bucket-region"), value) == AWS_OP_SUCCESS;
}
/* Whether any checksum header botocore parses into a HeadObject's checksum members has a value
 * (s3transfer/constants.py `FULL_OBJECT_CHECKSUM_ARGS`). */
static bool s_checksum_reported(const struct aws_http_headers *h) {
    static const char *names[] = {
        "x-amz-checksum-crc32", "x-amz-checksum-crc32c", "x-amz-checksum-crc64nvme", "x-amz-checksum-md5",
        "x-amz-checksum-sha1", "x-amz-checksum-sha256", "x-amz-checksum-sha512", "x-amz-checksum-xxhash3",
        "x-amz-checksum-xxhash64", "x-amz-checksum-xxhash128",
    };
    for (size_t i = 0; i < AWS_ARRAY_SIZE(names); i++) {
        struct aws_byte_cursor value = {0};
        if (aws_http_headers_get(h, aws_byte_cursor_from_c_str(names[i]), &value) == AWS_OP_SUCCESS && value.len) return true;
    }
    return false;
}
static int s_headers(struct aws_s3_meta_request *m, const struct aws_http_headers *h, int status, void *data) {
    (void)m;
    struct request_state *r = data;
    struct zaws_head_headers fields = {0};
    if (h) {
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("content-length"), &fields.length);
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("last-modified"), &fields.modified);
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("x-amz-storage-class"), &fields.storage_class);
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("x-amz-restore"), &fields.restore);
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("etag"), &fields.etag);
        fields.region_present = s_region_header(h, &fields.region);
        fields.checksum_type_present = aws_http_headers_get(h, aws_byte_cursor_from_c_str("x-amz-checksum-type"), &fields.checksum_type) == AWS_OP_SUCCESS;
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("x-amz-checksum-crc32"), &fields.checksum_crc32);
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("x-amz-checksum-crc32c"), &fields.checksum_crc32c);
        aws_http_headers_get(h, aws_byte_cursor_from_c_str("x-amz-checksum-crc64nvme"), &fields.checksum_crc64nvme);
        fields.checksum_reported = s_checksum_reported(h);
    }
    return r->headers ? r->headers(&fields, status, r->data) : AWS_OP_SUCCESS;
}
static int s_body(struct aws_s3_meta_request *m, const struct aws_byte_cursor *body, struct aws_s3_meta_request_receive_body_extra_info info, void *data) {
    struct request_state *r = data;
    struct aws_byte_cursor empty = {0};
    return r->body ? r->body(m, body ? *body : empty, info.range_start, info.ticket, r->data) : AWS_OP_SUCCESS;
}
static void s_finish(struct aws_s3_meta_request *m, const struct aws_s3_meta_request_result *result, void *data) {
    (void)m;
    struct request_state *r = data;
    struct zaws_result capture = { .error_code = AWS_ERROR_UNKNOWN };
    if (result) {
        capture.error_code = result->error_code;
        capture.response_status = result->response_status;
        if (result->error_response_body) capture.body = aws_byte_cursor_from_buf(result->error_response_body);
        if (result->error_response_operation_name) capture.operation = aws_byte_cursor_from_string(result->error_response_operation_name);
        capture.region_header_present = s_region_header(result->error_response_headers, &capture.region_header);
    }
    if (r->finish) r->finish(&capture, r->data);
}
static void s_shutdown(void *data) {
    struct request_state *r = data;
    if (r->shutdown) r->shutdown(r->data);
    s_request_free(r);
}
static void s_progress(struct aws_s3_meta_request *m, const struct aws_s3_meta_request_progress *progress, void *data) {
    (void)m;
    struct request_state *r = data;
    if (r->progress) r->progress(progress->bytes_transferred, r->data);
}
static struct aws_s3_meta_request_options s_request_meta_options(struct request_state *r, const struct aws_uri *endpoint) {
    struct aws_s3_meta_request_options opts = {0};
    opts.message = r->message; opts.endpoint = endpoint;
    opts.user_data = r; opts.finish_callback = s_finish; opts.shutdown_callback = s_shutdown;
    opts.progress_callback = r->progress ? s_progress : NULL;
    return opts;
}
static struct aws_s3_meta_request_options s_get_object_meta_options(struct request_state *r, const struct zaws_request_options *o, const struct aws_uri *endpoint) {
    struct aws_s3_meta_request_options opts = s_request_meta_options(r, endpoint);
    if (o->single_request) {
        /* A DEFAULT meta request sends the message as is: one GET without a Range, whose body
         * arrives at offset zero, or at the Content-Range start, into either sink. */
        opts.type = AWS_S3_META_REQUEST_TYPE_DEFAULT;
        opts.operation_name = aws_byte_cursor_from_c_str("GetObject");
    } else {
        opts.type = AWS_S3_META_REQUEST_TYPE_GET_OBJECT;
    }
    if (o->has_body_callback) {
        opts.body_callback_ex = s_body;
        /* A body callback gets parts in object order unless it asks otherwise, which holds every
         * completed part's pool buffer behind the slowest earlier one. The writers place each range
         * at its offset, so delivering parts as they complete frees those buffers. aws-c-s3 still
         * delivers in order when a whole-object checksum must hash the body in order. */
        opts.out_of_order_delivery = AWS_TRIBOOL_TRUE;
        if (o->check_object_size) opts.headers_callback = s_headers;
    } else { opts.recv_filepath = o->filepath; opts.recv_file_option = AWS_S3_RECV_FILE_CREATE_OR_REPLACE; opts.recv_file_delete_on_failure = false; }
    return opts;
}
static struct aws_s3_meta_request_options s_head_object_meta_options(struct request_state *r, const struct zaws_request_options *o, const struct aws_uri *endpoint) {
    struct aws_s3_meta_request_options opts = s_request_meta_options(r, endpoint);
    opts.type = AWS_S3_META_REQUEST_TYPE_DEFAULT;
    opts.operation_name = aws_byte_cursor_from_c_str(o->kind == ZAWS_REQUEST_HEAD_BUCKET ? "HeadBucket" : "HeadObject");
    opts.headers_callback = s_headers;
    return opts;
}
/* One DeleteObject as a DEFAULT meta request, which aws-c-s3 sends as given, as upstream's CRT
 * transfer manager sends it (s3transfer/crt.py `_default_get_make_request_args`). */
static struct aws_s3_meta_request_options s_delete_object_meta_options(struct request_state *r, const struct aws_uri *endpoint) {
    struct aws_s3_meta_request_options opts = s_request_meta_options(r, endpoint);
    opts.type = AWS_S3_META_REQUEST_TYPE_DEFAULT;
    opts.operation_name = aws_byte_cursor_from_c_str("DeleteObject");
    return opts;
}
static struct aws_s3_meta_request_options s_put_object_meta_options(struct request_state *r, const struct zaws_request_options *o, const struct aws_uri *endpoint) {
    struct aws_s3_meta_request_options opts = s_request_meta_options(r, endpoint);
    opts.type = AWS_S3_META_REQUEST_TYPE_PUT_OBJECT;
    opts.send_filepath = o->filepath;
    return opts;
}
static struct aws_s3_meta_request_options s_meta_options(struct request_state *r, const struct zaws_request_options *o, const struct aws_uri *endpoint) {
    switch (o->kind) {
    case ZAWS_REQUEST_GET: return s_get_object_meta_options(r, o, endpoint);
    case ZAWS_REQUEST_HEAD:
    case ZAWS_REQUEST_HEAD_BUCKET: return s_head_object_meta_options(r, o, endpoint);
    case ZAWS_REQUEST_DELETE: return s_delete_object_meta_options(r, endpoint);
    case ZAWS_REQUEST_PUT: break;
    }
    return s_put_object_meta_options(r, o, endpoint);
}
void zaws_request_option_snapshot(const struct zaws_request_options *o, struct zaws_option_snapshot *out) {
    struct request_state r = {0};
    struct aws_s3_meta_request_options opts = s_meta_options(&r, o, NULL);
    *out = (struct zaws_option_snapshot){ .kind = opts.type, .out_of_order = opts.out_of_order_delivery, .has_hint = opts.object_size_hint != NULL, .body = opts.body_callback_ex != NULL, .recv_delete = opts.recv_file_delete_on_failure, .progress = opts.progress_callback != NULL, .headers = opts.headers_callback != NULL, .hint = opts.object_size_hint ? *opts.object_size_hint : 0, .operation = opts.operation_name, .recv_path = opts.recv_filepath, .send_path = opts.send_filepath };
}
static void s_configure_checksum(struct zaws_runtime *runtime, struct request_state *r, const struct zaws_request_options *o, struct aws_s3_meta_request_options *opts) {
    if (o->kind == ZAWS_REQUEST_GET && (o->validate_checksum || runtime->response_checksum)) {
        r->checksum.validate_response_checksum = true;
        if (o->expected_checksum.len) {
            r->checksum.expected_checksum = o->expected_checksum;
            r->checksum.expected_checksum_algorithm = (enum aws_s3_checksum_algorithm)o->expected_checksum_algorithm;
        } else if (o->checksum_unavailable) {
            r->checksum.response_checksum_validation_mode = AWS_SCVM_REQUEST_ONLY;
        }
        opts->checksum_config = &r->checksum;
    } else if (o->kind == ZAWS_REQUEST_PUT && (o->checksum_algorithm != AWS_SCA_NONE || runtime->request_checksum)) {
        r->checksum.location = AWS_SCL_TRAILER;
        r->checksum.checksum_algorithm = o->checksum_algorithm != AWS_SCA_NONE ? (enum aws_s3_checksum_algorithm)o->checksum_algorithm : AWS_SCA_CRC64NVME;
        opts->checksum_config = &r->checksum;
    }
}
static void s_snapshot_progress(uint64_t bytes, void *data) { (void)bytes; (void)data; }
void zaws_configured_request_snapshot(struct zaws_runtime *runtime, const struct zaws_request_options *o, bool progress, struct zaws_configured_snapshot *out) {
    struct request_state r = { .progress = progress ? s_snapshot_progress : NULL };
    struct aws_s3_meta_request_options opts = s_meta_options(&r, o, &runtime->endpoint);
    s_configure_checksum(runtime, &r, o, &opts);
    *out = (struct zaws_configured_snapshot) {
        .meta = { .kind = opts.type, .out_of_order = opts.out_of_order_delivery, .has_hint = opts.object_size_hint != NULL, .body = opts.body_callback_ex != NULL, .recv_delete = opts.recv_file_delete_on_failure, .progress = opts.progress_callback != NULL, .headers = opts.headers_callback != NULL, .operation = opts.operation_name, .recv_path = opts.recv_filepath, .send_path = opts.send_filepath },
        .checksum_location = r.checksum.location, .checksum_algorithm = r.checksum.checksum_algorithm,
        .has_checksum = opts.checksum_config != NULL, .validate_response = r.checksum.validate_response_checksum,
        .validation_algorithms_null = r.checksum.validate_checksum_algorithms == NULL,
        .owns_checksum = opts.checksum_config == &r.checksum,
        .full_object_callback_null = r.checksum.full_object_checksum_callback == NULL,
        .validation_mode = r.checksum.response_checksum_validation_mode,
        .expected_checksum_algorithm = r.checksum.expected_checksum_algorithm,
        .expected_checksum = r.checksum.expected_checksum,
    };
}
int zaws_endpoint_request_path(struct aws_allocator *allocator, struct aws_byte_cursor base, struct aws_byte_cursor key, enum zaws_request_kind kind, struct aws_byte_buf *out) {
    if (aws_byte_buf_init(out, allocator, base.len + 1 + key.len)) return AWS_OP_ERR;
    if (aws_byte_buf_append_dynamic(out, &base)) goto fail;
    if (kind == ZAWS_REQUEST_HEAD_BUCKET) {
        if (!base.len && aws_byte_buf_append_byte_dynamic(out, '/')) goto fail;
    } else {
        if ((!base.len || base.ptr[base.len - 1] != '/') && aws_byte_buf_append_byte_dynamic(out, '/')) goto fail;
        if (aws_byte_buf_append_dynamic(out, &key)) goto fail;
    }
    return AWS_OP_SUCCESS;
fail:
    aws_byte_buf_clean_up(out);
    return AWS_OP_ERR;
}
static struct aws_input_stream *s_file_length_open(void *data, struct aws_allocator *allocator, const char *path) {
    (void)data;
    return aws_input_stream_new_from_file(allocator, path);
}
static int s_file_length_get(void *data, struct aws_input_stream *stream, int64_t *out) {
    (void)data;
    return aws_input_stream_get_length(stream, out);
}
static void s_file_length_release(void *data, struct aws_input_stream *stream) {
    (void)data;
    aws_input_stream_release(stream);
}
static const struct zaws_file_length_ops s_crt_file_length_ops = {
    .open = s_file_length_open, .get_length = s_file_length_get, .release = s_file_length_release,
};
int zaws_upload_length_with_ops(struct aws_allocator *allocator, struct aws_byte_cursor path, const struct zaws_file_length_ops *ops, uint64_t *out) {
    struct aws_string *filename = aws_string_new_from_cursor(allocator, &path);
    if (!filename) return AWS_OP_ERR;
    struct aws_input_stream *stream = ops->open(ops->data, allocator, aws_string_c_str(filename));
    aws_string_destroy(filename);
    if (!stream) return AWS_OP_ERR;
    int64_t length = 0;
    int rc = ops->get_length(ops->data, stream, &length);
    ops->release(ops->data, stream);
    if (length < 0) return aws_raise_error(AWS_ERROR_INVALID_ARGUMENT);
    if (rc) return AWS_OP_ERR;
    *out = (uint64_t)length;
    return AWS_OP_SUCCESS;
}
int zaws_upload_length(struct aws_allocator *allocator, struct aws_byte_cursor path, uint64_t *out) {
    return zaws_upload_length_with_ops(allocator, path, &s_crt_file_length_ops, out);
}
struct aws_s3_meta_request *zaws_submit(struct zaws_runtime *runtime, const struct zaws_request_options *o, zaws_headers_fn *headers, zaws_body_fn *body, zaws_finish_fn *finish, zaws_progress_fn *progress, aws_simple_completion_callback *shutdown, void *data) {
    struct request_state *r = aws_mem_calloc(runtime->allocator, 1, sizeof(*r));
    if (!r) return NULL;
    r->allocator = runtime->allocator;
    r->headers = headers; r->body = body; r->finish = finish; r->progress = progress; r->shutdown = shutdown; r->data = data;
    struct aws_byte_buf path = {0};
    if (zaws_endpoint_request_path(r->allocator, runtime->endpoint.path, o->key, o->kind, &path)) goto fail;
    struct aws_byte_cursor method;
    switch (o->kind) {
    case ZAWS_REQUEST_GET: method = aws_http_method_get; break;
    case ZAWS_REQUEST_PUT: method = aws_http_method_put; break;
    case ZAWS_REQUEST_DELETE: method = aws_http_method_delete; break;
    case ZAWS_REQUEST_HEAD:
    case ZAWS_REQUEST_HEAD_BUCKET:
    default: method = aws_http_method_head; break;
    }
    bool put = o->kind == ZAWS_REQUEST_PUT;
    uint64_t length = 0;
    if (put && zaws_upload_length(r->allocator, o->filepath, &length)) goto fail;
    struct aws_byte_cursor user_agent = o->user_agent.len ? o->user_agent : aws_byte_cursor_from_string(runtime->user_agent);
    r->message = zaws_message_new(runtime->endpoint.authority, aws_byte_cursor_from_buf(&path), method, put ? &length : NULL, put ? o->content_type : (struct aws_byte_cursor){0}, o->if_none_match, o->if_match, o->request_payer, o->headers, o->header_count, user_agent);
    aws_byte_buf_clean_up(&path);
    if (!r->message) goto fail;
    struct aws_s3_meta_request_options opts = s_meta_options(r, o, &runtime->endpoint);
    s_configure_checksum(runtime, r, o, &opts);
    struct aws_s3_meta_request *meta = aws_s3_client_make_meta_request(runtime->client, &opts);
    if (!meta) goto fail;
    return meta;
fail: {
    int error = aws_last_error();
    aws_byte_buf_clean_up(&path);
    s_request_free(r);
    aws_raise_error(error ? error : AWS_ERROR_UNKNOWN);
    return NULL;
}
}
void zaws_runtime_endpoint(struct zaws_runtime *runtime, struct aws_byte_cursor *authority, struct aws_byte_cursor *path) {
    *authority = runtime->endpoint.authority;
    *path = runtime->endpoint.path;
}
int zaws_message_add_header(struct aws_http_message *message, struct aws_byte_cursor name, struct aws_byte_cursor value) {
    struct aws_http_header header = { .name = name, .value = value };
    return aws_http_message_add_header(message, header);
}
static int s_message_body(struct aws_s3_meta_request *m, const struct aws_byte_cursor *body, uint64_t offset, void *data) {
    struct request_state *r = data;
    struct aws_byte_cursor empty = {0};
    return r->body ? r->body(m, body ? *body : empty, offset, NULL, r->data) : AWS_OP_SUCCESS;
}
static void s_message_telemetry(struct aws_s3_meta_request *m, struct aws_s3_request_metrics *metrics, void *data) {
    (void)m;
    struct request_state *r = data;
    int status = 0;
    if (aws_s3_request_metrics_get_response_status_code(metrics, &status)) status = 0;
    if (r->telemetry) r->telemetry(status, r->data);
}
struct aws_s3_meta_request *zaws_submit_message(struct zaws_runtime *runtime, struct aws_http_message *message, struct aws_byte_cursor operation, zaws_body_fn *body, zaws_finish_fn *finish, zaws_telemetry_fn *telemetry, aws_simple_completion_callback *shutdown, void *data) {
    struct request_state *r = aws_mem_calloc(runtime->allocator, 1, sizeof(*r));
    if (!r) return NULL;
    r->allocator = runtime->allocator;
    r->message = aws_http_message_acquire(message);
    r->body = body; r->finish = finish; r->telemetry = telemetry; r->shutdown = shutdown; r->data = data;
    struct aws_s3_meta_request_options opts = {0};
    opts.type = AWS_S3_META_REQUEST_TYPE_DEFAULT;
    opts.operation_name = operation;
    opts.signing_config = &runtime->signing;
    opts.message = r->message; opts.endpoint = &runtime->endpoint;
    opts.user_data = r; opts.body_callback = s_message_body; opts.finish_callback = s_finish;
    opts.telemetry_callback = s_message_telemetry; opts.shutdown_callback = s_shutdown;
    struct aws_s3_meta_request *meta = aws_s3_client_make_meta_request(runtime->client, &opts);
    if (!meta) s_request_free(r);
    return meta;
}
/* Keep pool storage fallible: aws_mem_calloc aborts when an allocator returns NULL. */
void *zaws_allocate_zeroed(struct aws_allocator *allocator, size_t count, size_t size) {
    AWS_FATAL_PRECONDITION(allocator != NULL);
    AWS_FATAL_PRECONDITION(count != 0 && size != 0);
    AWS_FATAL_PRECONDITION(allocator->mem_calloc || allocator->mem_acquire);
    if (count > SIZE_MAX / size) return NULL;
    if (allocator->mem_calloc) return allocator->mem_calloc(allocator, count, size);
    const size_t bytes = count * size;
    void *memory = allocator->mem_acquire(allocator, bytes);
    if (memory) memset(memory, 0, bytes);
    return memory;
}

struct allocator_adapter { struct aws_allocator allocator; void *(*acquire)(void *, size_t); void (*release)(void *, void *); void *data; };
static void *s_acquire(struct aws_allocator *allocator, size_t size) { struct allocator_adapter *a = allocator->impl; return a->acquire(a->data, size); }
static void s_release(struct aws_allocator *allocator, void *ptr) { struct allocator_adapter *a = allocator->impl; a->release(a->data, ptr); }
struct aws_allocator *zaws_allocator_new(void *(*acquire)(void *, size_t), void (*release)(void *, void *), void *data) {
    struct allocator_adapter *a = aws_mem_calloc(rust_crt_allocator(), 1, sizeof(*a));
    if (!a) return NULL;
    a->acquire = acquire; a->release = release; a->data = data;
    a->allocator.mem_acquire = s_acquire; a->allocator.mem_release = s_release; a->allocator.impl = a;
    return &a->allocator;
}
void zaws_allocator_destroy(struct aws_allocator *a) { aws_mem_release(rust_crt_allocator(), a); }
/* The standard logger's stderr writer and formatter on a foreground channel, which writes
 * each record on the thread that logs it. The standard logger's background channel writes
 * from its own thread, so its records could reach stderr after lines the CLI wrote later,
 * such as a listing summary printed once the runtime has shut down. */
struct zaws_logger {
    struct aws_logger logger;
    struct aws_log_writer writer;
    struct aws_log_formatter formatter;
    struct aws_log_channel channel;
};
void *zaws_logger_new(void) {
    struct aws_allocator *allocator = rust_crt_allocator();
    struct zaws_logger *l = aws_mem_calloc(allocator, 1, sizeof(*l));
    if (!l) return NULL;
    struct aws_log_writer_file_options writer = { .file = stderr };
    struct aws_log_formatter_standard_options formatter = { .date_format = AWS_DATE_FORMAT_ISO_8601 };
    if (aws_log_writer_init_file(&l->writer, allocator, &writer)) goto writer_failed;
    if (aws_log_formatter_init_default(&l->formatter, allocator, &formatter)) goto formatter_failed;
    if (aws_log_channel_init_foreground(&l->channel, allocator, &l->writer)) goto channel_failed;
    if (aws_logger_init_from_external(&l->logger, allocator, &l->formatter, &l->channel, &l->writer, AWS_LL_DEBUG)) goto logger_failed;
    aws_logger_set(&l->logger); return l;
logger_failed: aws_log_channel_clean_up(&l->channel);
channel_failed: aws_log_formatter_clean_up(&l->formatter);
formatter_failed: aws_log_writer_clean_up(&l->writer);
writer_failed: aws_mem_release(allocator, l); return NULL;
}
/* aws_logger_clean_up releases only the logger of an external pipeline. */
void zaws_logger_destroy(void *ptr) {
    struct zaws_logger *l = ptr;
    if (!l) return;
    aws_logger_set(NULL); aws_logger_clean_up(&l->logger);
    aws_log_channel_clean_up(&l->channel); aws_log_formatter_clean_up(&l->formatter); aws_log_writer_clean_up(&l->writer);
    aws_mem_release(rust_crt_allocator(), l);
}
void zaws_debug_emit(struct aws_byte_cursor logger, const char *message) {
    struct aws_date_time now;
    aws_date_time_init_now(&now);
    fprintf(stderr, "%04u-%02u-%02u %02u:%02u:%02u,%03u - %.*s - DEBUG - %s\n",
        aws_date_time_year(&now, true), aws_date_time_month(&now, true) + 1,
        aws_date_time_month_day(&now, true), aws_date_time_hour(&now, true),
        aws_date_time_minute(&now, true), aws_date_time_second(&now, true),
        (unsigned)(aws_date_time_as_millis(&now) % 1000), (int)logger.len, logger.ptr, message);
}
void zaws_proxy_snapshot(struct zaws_runtime *r, struct zaws_proxy_snapshot *out) {
    const struct aws_http_proxy_options *p = &r->proxy.options;
    *out = (struct zaws_proxy_snapshot){ .host = p->host, .port = p->port, .connection_type = p->connection_type, .strategy = s_proxy_auth(p->proxy_strategy) != NULL, .tls = p->tls_options != NULL, .env_disabled = r->s3_proxy_env.env_var_type == AWS_HPEV_DISABLE, .configured = s_proxy_connection_options(&r->proxy) != NULL };
}
bool zaws_runtime_has_custom_tls(struct zaws_runtime *runtime) { return runtime->tls != NULL; }
int zaws_callback_capture(const struct aws_byte_cursor *names, const struct aws_byte_cursor *values, size_t count, int status, int error_code, zaws_headers_fn *headers, zaws_finish_fn *finish, void *data) {
    struct aws_http_headers *h = aws_http_headers_new(rust_crt_allocator());
    if (!h) return AWS_OP_ERR;
    for (size_t i = 0; i < count; i++) {
        if (aws_http_headers_add(h, names[i], values[i])) { aws_http_headers_release(h); return AWS_OP_ERR; }
    }
    struct request_state r = { .headers = headers, .finish = finish, .data = data };
    int rc = s_headers(NULL, h, status, &r);
    struct aws_s3_meta_request_result result = { .error_response_headers = h, .response_status = status, .error_code = error_code };
    s_finish(NULL, &result, &r);
    aws_http_headers_release(h);
    return rc;
}
