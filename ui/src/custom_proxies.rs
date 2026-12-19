//! The app's own proxies of 进阶配置 → 自定义 → 代理: each one kept as the raw mapping the Core
//! parses, since every type reads its own keys. FlClash: lib/views/profiles/custom/
//! custom_proxy_edit.dart and custom_proxy_fields.dart, lib/models/clash_config.dart
//! (`CustomProxy`), lib/enum/enum.dart (`ProxyField`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CustomProxy {
    pub id: String,
    pub definition: Value,
    /// `emptyOptions`: options the form lists with no value yet, by field name, which the
    /// definition cannot hold since the Core reads every key in it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub empty_options: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Secret,
    Number,
    Toggle,
    Choice,
    List,
    Map,
    /// PEM text, or a file path the Core reads, edited on a page of its own.
    Certificate,
    PrivateKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Authentication,
    Transport,
    Tls,
    Other,
    Connection,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Section::Authentication => "认证",
            Section::Transport => "传输协议",
            Section::Tls => "TLS",
            Section::Other => "其他",
            Section::Connection => "连接",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub path: &'static [&'static str],
    pub kind: Kind,
    pub label: &'static str,
    /// `onDemand`: left for the user to add even when a choice makes it available.
    pub on_demand: bool,
}

const fn f(
    name: &'static str,
    path: &'static [&'static str],
    kind: Kind,
    label: &'static str,
) -> Field {
    Field {
        name,
        path,
        kind,
        label,
        on_demand: false,
    }
}

/// `ProxyField.extra`.
const fn e(
    name: &'static str,
    path: &'static [&'static str],
    kind: Kind,
    label: &'static str,
) -> Field {
    Field {
        on_demand: true,
        ..f(name, path, kind, label)
    }
}

use Kind::{Certificate, Choice, List, Map as MapKind, Number, PrivateKey, Secret, Text, Toggle};

/// `ProxyField.values` in order, with `label`.
pub static FIELDS: &[Field] = &[
    f("username", &["username"], Text, "用户名"),
    f("password", &["password"], Secret, "密码"),
    f("uuid", &["uuid"], Text, "UUID"),
    f("psk", &["psk"], Secret, "预共享密钥"),
    f("key", &["key"], Secret, "密钥"),
    f("privateKey", &["private-key"], Secret, "私钥"),
    f("sshPrivateKey", &["private-key"], PrivateKey, "私钥"),
    f("publicKey", &["public-key"], Text, "公钥"),
    f("ca", &["ca"], Certificate, "CA 证书"),
    e("openVpnCert", &["cert"], Certificate, "客户端证书"),
    e("openVpnKey", &["key"], PrivateKey, "客户端私钥"),
    e("tlsAuth", &["tls-auth"], PrivateKey, "TLS Auth"),
    e("tlsCrypt", &["tls-crypt"], PrivateKey, "TLS Crypt"),
    e("tlsCryptV2", &["tls-crypt-v2"], PrivateKey, "TLS Crypt v2"),
    f(
        "privateKeyPassphrase",
        &["private-key-passphrase"],
        Secret,
        "私钥密码",
    ),
    f("preSharedKey", &["pre-shared-key"], Secret, "预共享密钥"),
    f("authStr", &["auth-str"], Secret, "密码"),
    e("token", &["token"], Secret, "令牌"),
    e("hysteriaAuth", &["auth"], Secret, "Auth (Base64)"),
    e("userkey", &["userkey"], Secret, "用户密钥"),
    f("cipher", &["cipher"], Choice, "加密方式"),
    f("alterId", &["alterId"], Number, "Alter ID"),
    e("openVpnProto", &["proto"], Choice, "协议"),
    e("openVpnAuth", &["auth"], Choice, "HMAC Auth"),
    f("protocol", &["protocol"], Choice, "协议"),
    f("obfs", &["obfs"], Choice, "混淆"),
    f("transport", &["transport"], Choice, "传输协议"),
    f("up", &["up"], Text, "上行带宽"),
    f("down", &["down"], Text, "下行带宽"),
    e("upSpeed", &["up-speed"], Number, "上行带宽 (Mbps)"),
    e("downSpeed", &["down-speed"], Number, "下行带宽 (Mbps)"),
    f("network", &["network"], Choice, "网络"),
    f("flow", &["flow"], Choice, "Flow"),
    e("encryption", &["encryption"], Text, "加密"),
    e("packetEncoding", &["packet-encoding"], Choice, "数据包编码"),
    e("xudp", &["xudp"], Toggle, "XUDP"),
    e("packetAddr", &["packet-addr"], Toggle, "PacketAddr"),
    e(
        "globalPadding",
        &["global-padding"],
        Toggle,
        "Global Padding",
    ),
    e(
        "authenticatedLength",
        &["authenticated-length"],
        Toggle,
        "Authenticated Length",
    ),
    f("wsPath", &["ws-opts", "path"], Text, "WebSocket Path"),
    f(
        "wsHost",
        &["ws-opts", "headers", "Host"],
        Text,
        "WebSocket Host",
    ),
    f(
        "wsHeaders",
        &["ws-opts", "headers"],
        MapKind,
        "WebSocket 请求头",
    ),
    f(
        "wsMaxEarlyData",
        &["ws-opts", "max-early-data"],
        Number,
        "Max Early Data",
    ),
    f(
        "wsEarlyDataHeaderName",
        &["ws-opts", "early-data-header-name"],
        Text,
        "Early Data Header",
    ),
    f(
        "wsHttpUpgrade",
        &["ws-opts", "v2ray-http-upgrade"],
        Toggle,
        "HTTPUpgrade",
    ),
    f(
        "wsHttpUpgradeFastOpen",
        &["ws-opts", "v2ray-http-upgrade-fast-open"],
        Toggle,
        "HTTPUpgrade Fast Open",
    ),
    f("httpMethod", &["http-opts", "method"], Text, "HTTP Method"),
    f("httpPath", &["http-opts", "path"], List, "HTTP Path"),
    f(
        "httpHost",
        &["http-opts", "headers", "Host"],
        List,
        "HTTP Host",
    ),
    f(
        "httpHeaders",
        &["http-opts", "headers"],
        MapKind,
        "HTTP 请求头",
    ),
    f("h2Host", &["h2-opts", "host"], List, "HTTP/2 Host"),
    f("h2Path", &["h2-opts", "path"], Text, "HTTP/2 Path"),
    f(
        "grpcServiceName",
        &["grpc-opts", "grpc-service-name"],
        Text,
        "gRPC Service Name",
    ),
    e(
        "grpcUserAgent",
        &["grpc-opts", "grpc-user-agent"],
        Text,
        "gRPC: 用户代理",
    ),
    e(
        "grpcPingInterval",
        &["grpc-opts", "ping-interval"],
        Number,
        "gRPC: Ping 间隔（秒）",
    ),
    e(
        "grpcMaxConnections",
        &["grpc-opts", "max-connections"],
        Number,
        "gRPC: 最大连接数",
    ),
    e(
        "grpcMinStreams",
        &["grpc-opts", "min-streams"],
        Number,
        "gRPC: 最少流数",
    ),
    e(
        "grpcMaxStreams",
        &["grpc-opts", "max-streams"],
        Number,
        "gRPC: 最大流数",
    ),
    f("xhttpPath", &["xhttp-opts", "path"], Text, "XHTTP Path"),
    f("xhttpHost", &["xhttp-opts", "host"], Text, "XHTTP Host"),
    e("xhttpMode", &["xhttp-opts", "mode"], Choice, "XHTTP Mode"),
    e(
        "xhttpHeaders",
        &["xhttp-opts", "headers"],
        MapKind,
        "XHTTP 请求头",
    ),
    e(
        "xhttpNoGrpcHeader",
        &["xhttp-opts", "no-grpc-header"],
        Toggle,
        "XHTTP No gRPC Header",
    ),
    e(
        "xhttpPaddingBytes",
        &["xhttp-opts", "x-padding-bytes"],
        Text,
        "X-Padding Bytes",
    ),
    e(
        "xhttpPaddingObfsMode",
        &["xhttp-opts", "x-padding-obfs-mode"],
        Toggle,
        "X-Padding Obfs Mode",
    ),
    e(
        "xhttpPaddingKey",
        &["xhttp-opts", "x-padding-key"],
        Text,
        "X-Padding Key",
    ),
    e(
        "xhttpPaddingHeader",
        &["xhttp-opts", "x-padding-header"],
        Text,
        "X-Padding Header",
    ),
    e(
        "xhttpPaddingPlacement",
        &["xhttp-opts", "x-padding-placement"],
        Text,
        "X-Padding Placement",
    ),
    e(
        "xhttpPaddingMethod",
        &["xhttp-opts", "x-padding-method"],
        Text,
        "X-Padding Method",
    ),
    e(
        "xhttpUplinkMethod",
        &["xhttp-opts", "uplink-http-method"],
        Text,
        "Uplink HTTP Method",
    ),
    e(
        "xhttpSessionPlacement",
        &["xhttp-opts", "session-placement"],
        Text,
        "Session Placement",
    ),
    e(
        "xhttpSessionKey",
        &["xhttp-opts", "session-key"],
        Text,
        "Session Key",
    ),
    e(
        "xhttpSessionTable",
        &["xhttp-opts", "session-table"],
        Text,
        "Session Table",
    ),
    e(
        "xhttpSessionLength",
        &["xhttp-opts", "session-length"],
        Text,
        "Session Length",
    ),
    e(
        "xhttpSeqPlacement",
        &["xhttp-opts", "seq-placement"],
        Text,
        "Seq Placement",
    ),
    e("xhttpSeqKey", &["xhttp-opts", "seq-key"], Text, "Seq Key"),
    e(
        "xhttpUplinkDataPlacement",
        &["xhttp-opts", "uplink-data-placement"],
        Text,
        "Uplink Data Placement",
    ),
    e(
        "xhttpUplinkDataKey",
        &["xhttp-opts", "uplink-data-key"],
        Text,
        "Uplink Data Key",
    ),
    e(
        "xhttpUplinkChunkSize",
        &["xhttp-opts", "uplink-chunk-size"],
        Text,
        "Uplink Chunk Size",
    ),
    e(
        "xhttpMaxPostBytes",
        &["xhttp-opts", "sc-max-each-post-bytes"],
        Text,
        "单次 POST 最大字节数",
    ),
    e(
        "xhttpMinPostsInterval",
        &["xhttp-opts", "sc-min-posts-interval-ms"],
        Text,
        "POST 最小间隔（毫秒）",
    ),
    e(
        "xhttpReuse",
        &["xhttp-opts", "reuse-settings"],
        MapKind,
        "XHTTP Reuse Settings",
    ),
    f("mkcpSeed", &["mkcp-opts", "seed"], Secret, "mKCP Seed"),
    f(
        "mkcpHeader",
        &["mkcp-opts", "header"],
        Choice,
        "mKCP Header",
    ),
    f("mekyaUrl", &["mekya-opts", "url"], Text, "Mekya URL"),
    e("masqueNetwork", &["network"], Choice, "网络"),
    e("masqueUri", &["uri"], Text, "URI"),
    f("headers", &["headers"], MapKind, "请求头"),
    f("tls", &["tls"], Toggle, "TLS"),
    f("sni", &["sni"], Text, "SNI"),
    f("servername", &["servername"], Text, "SNI"),
    f("alpn", &["alpn"], List, "ALPN"),
    f(
        "skipCertVerify",
        &["skip-cert-verify"],
        Toggle,
        "跳过证书验证",
    ),
    e("disableSni", &["disable-sni"], Toggle, "禁用 SNI"),
    e("fingerprint", &["fingerprint"], Text, "证书指纹"),
    e("certificate", &["certificate"], Certificate, "客户端证书"),
    e(
        "clientPrivateKey",
        &["private-key"],
        PrivateKey,
        "客户端私钥",
    ),
    e(
        "nameCertVerify",
        &["name-cert-verify"],
        Text,
        "证书校验名称",
    ),
    f(
        "clientFingerprint",
        &["client-fingerprint"],
        Choice,
        "客户端指纹",
    ),
    f(
        "realityPublicKey",
        &["reality-opts", "public-key"],
        Text,
        "Reality Public Key",
    ),
    f(
        "realityShortId",
        &["reality-opts", "short-id"],
        Text,
        "Reality Short ID",
    ),
    e(
        "realityMlkem",
        &["reality-opts", "support-x25519mlkem768"],
        Toggle,
        "Reality X25519MLKEM768",
    ),
    e("ech", &["ech-opts", "enable"], Toggle, "ECH"),
    e("echConfig", &["ech-opts", "config"], Text, "ECH Config"),
    e(
        "echQueryServerName",
        &["ech-opts", "query-server-name"],
        Text,
        "ECH Query Server Name",
    ),
    e(
        "shadowTlsPassword",
        &["shadow-tls-opts", "password"],
        Secret,
        "ShadowTLS: 密码",
    ),
    e(
        "shadowTlsVersion",
        &["shadow-tls-opts", "version"],
        Number,
        "ShadowTLS: 协议版本",
    ),
    e(
        "jlsUsername",
        &["jls-opts", "username"],
        Text,
        "JLS: 用户名",
    ),
    e(
        "jlsPassword",
        &["jls-opts", "password"],
        Secret,
        "JLS: 密码",
    ),
    f("plugin", &["plugin"], Choice, "插件"),
    f("pluginMode", &["plugin-opts", "mode"], Choice, "插件模式"),
    f("pluginHost", &["plugin-opts", "host"], Text, "插件主机"),
    f("pluginPath", &["plugin-opts", "path"], Text, "插件路径"),
    f(
        "pluginUsername",
        &["plugin-opts", "username"],
        Text,
        "插件用户名",
    ),
    f(
        "pluginPassword",
        &["plugin-opts", "password"],
        Secret,
        "插件密码",
    ),
    f(
        "pluginVersion",
        &["plugin-opts", "version"],
        Number,
        "协议版本",
    ),
    f(
        "pluginVersionHint",
        &["plugin-opts", "version-hint"],
        Choice,
        "TLS Version",
    ),
    f(
        "pluginRestlsScript",
        &["plugin-opts", "restls-script"],
        Text,
        "Restls Script",
    ),
    f("pluginKey", &["plugin-opts", "key"], Secret, "密钥"),
    f(
        "pluginCrypt",
        &["plugin-opts", "crypt"],
        Choice,
        "插件加密方式",
    ),
    f("pluginTls", &["plugin-opts", "tls"], Toggle, "TLS"),
    f("pluginMux", &["plugin-opts", "mux"], Toggle, "Mux"),
    f(
        "pluginSkipCertVerify",
        &["plugin-opts", "skip-cert-verify"],
        Toggle,
        "跳过证书验证",
    ),
    e(
        "pluginFingerprint",
        &["plugin-opts", "fingerprint"],
        Text,
        "证书指纹",
    ),
    e(
        "pluginCertificate",
        &["plugin-opts", "certificate"],
        Certificate,
        "客户端证书",
    ),
    e(
        "pluginPrivateKey",
        &["plugin-opts", "private-key"],
        PrivateKey,
        "客户端私钥",
    ),
    e(
        "pluginNameCertVerify",
        &["plugin-opts", "name-cert-verify"],
        Text,
        "证书校验名称",
    ),
    e("pluginAlpn", &["plugin-opts", "alpn"], List, "ALPN"),
    e(
        "pluginHeaders",
        &["plugin-opts", "headers"],
        MapKind,
        "请求头",
    ),
    e(
        "pluginHttpUpgrade",
        &["plugin-opts", "v2ray-http-upgrade"],
        Toggle,
        "HTTPUpgrade",
    ),
    e(
        "pluginHttpUpgradeFastOpen",
        &["plugin-opts", "v2ray-http-upgrade-fast-open"],
        Toggle,
        "HTTPUpgrade Fast Open",
    ),
    e(
        "pluginEch",
        &["plugin-opts", "ech-opts", "enable"],
        Toggle,
        "ECH",
    ),
    e(
        "pluginEchConfig",
        &["plugin-opts", "ech-opts", "config"],
        Text,
        "ECH Config",
    ),
    e(
        "pluginEchQueryServerName",
        &["plugin-opts", "ech-opts", "query-server-name"],
        Text,
        "ECH Query Server Name",
    ),
    f("udpOverTcp", &["udp-over-tcp"], Toggle, "UDP over TCP"),
    e(
        "udpOverTcpVersion",
        &["udp-over-tcp-version"],
        Number,
        "UDP over TCP: 协议版本",
    ),
    e(
        "trojanSs",
        &["ss-opts", "enabled"],
        Toggle,
        "Shadowsocks AEAD",
    ),
    f(
        "trojanSsMethod",
        &["ss-opts", "method"],
        Choice,
        "Shadowsocks: 加密方式",
    ),
    f(
        "trojanSsPassword",
        &["ss-opts", "password"],
        Secret,
        "Shadowsocks: 密码",
    ),
    f("protocolParam", &["protocol-param"], Text, "协议参数"),
    f("obfsParam", &["obfs-param"], Text, "混淆参数"),
    f("obfsPassword", &["obfs-password"], Secret, "混淆密码"),
    f("obfsSecret", &["obfs"], Secret, "混淆密码"),
    f("obfsMode", &["obfs-opts", "mode"], Choice, "混淆模式"),
    f("obfsHost", &["obfs-opts", "host"], Text, "混淆主机"),
    f(
        "obfsOptsUsername",
        &["obfs-opts", "username"],
        Text,
        "混淆: 用户名",
    ),
    f(
        "obfsOptsPassword",
        &["obfs-opts", "password"],
        Secret,
        "混淆密码",
    ),
    f(
        "obfsOptsVersion",
        &["obfs-opts", "version"],
        Number,
        "混淆: 协议版本",
    ),
    e("obfsOptsAlpn", &["obfs-opts", "alpn"], List, "ALPN"),
    e(
        "obfsOptsFingerprint",
        &["obfs-opts", "fingerprint"],
        Text,
        "证书指纹",
    ),
    e(
        "obfsOptsCertificate",
        &["obfs-opts", "certificate"],
        Certificate,
        "客户端证书",
    ),
    e(
        "obfsOptsPrivateKey",
        &["obfs-opts", "private-key"],
        PrivateKey,
        "客户端私钥",
    ),
    e(
        "obfsOptsNameCertVerify",
        &["obfs-opts", "name-cert-verify"],
        Text,
        "证书校验名称",
    ),
    e(
        "obfsOptsSkipCertVerify",
        &["obfs-opts", "skip-cert-verify"],
        Toggle,
        "跳过证书验证",
    ),
    f("version", &["version"], Number, "协议版本"),
    e("reuse", &["reuse"], Toggle, "连接复用"),
    e("snellMode", &["mode"], Choice, "模式"),
    e(
        "obfsMinPacketSize",
        &["obfs-min-packet-size"],
        Number,
        "混淆: 最小数据包大小",
    ),
    e(
        "obfsMaxPacketSize",
        &["obfs-max-packet-size"],
        Number,
        "混淆: 最大数据包大小",
    ),
    f("ports", &["ports"], Text, "端口跳跃"),
    f("hopInterval", &["hop-interval"], Text, "跳跃间隔"),
    e("obfsProtocol", &["obfs-protocol"], Text, "混淆: 协议"),
    f(
        "congestionController",
        &["congestion-controller"],
        Choice,
        "拥塞控制",
    ),
    f("udpRelayMode", &["udp-relay-mode"], Choice, "UDP 中继模式"),
    e("cwnd", &["cwnd"], Number, "CWND"),
    e("bbrProfile", &["bbr-profile"], Choice, "BBR Profile"),
    e(
        "udpOverStream",
        &["udp-over-stream"],
        Toggle,
        "UDP over Stream",
    ),
    e(
        "udpOverStreamVersion",
        &["udp-over-stream-version"],
        Number,
        "UDP over Stream: 协议版本",
    ),
    e("fastOpen", &["fast-open"], Toggle, "Fast Open"),
    e("serverIp", &["ip"], Text, "服务器 IP"),
    e(
        "heartbeatInterval",
        &["heartbeat-interval"],
        Number,
        "心跳间隔（毫秒）",
    ),
    e(
        "requestTimeout",
        &["request-timeout"],
        Number,
        "请求超时（毫秒）",
    ),
    e(
        "handshakeTimeout",
        &["handshake-timeout"],
        Number,
        "握手超时（秒）",
    ),
    e(
        "handshakeOnly",
        &["handshake-only"],
        Toggle,
        "固定出口（仅握手走前置代理）",
    ),
    e(
        "keepAliveInterval",
        &["keep-alive-interval"],
        Number,
        "保活间隔（毫秒）",
    ),
    e("quicVersions", &["quic-versions"], List, "QUIC 版本"),
    e(
        "maxUdpRelayPacketSize",
        &["max-udp-relay-packet-size"],
        Number,
        "UDP 中继数据包上限",
    ),
    e(
        "maxOpenStreams",
        &["max-open-streams"],
        Number,
        "最大并发流数",
    ),
    e(
        "maxDatagramFrameSize",
        &["max-datagram-frame-size"],
        Number,
        "数据报帧大小上限",
    ),
    e(
        "recvWindowConn",
        &["recv-window-conn"],
        Number,
        "流接收窗口",
    ),
    e("recvWindow", &["recv-window"], Number, "连接接收窗口"),
    e(
        "initialStreamWindow",
        &["initial-stream-receive-window"],
        Number,
        "流初始接收窗口",
    ),
    e(
        "maxStreamWindow",
        &["max-stream-receive-window"],
        Number,
        "流最大接收窗口",
    ),
    f("quic", &["quic"], Toggle, "QUIC"),
    f(
        "quicCongestionControl",
        &["quic-congestion-control"],
        Choice,
        "QUIC: 拥塞控制",
    ),
    e(
        "quicSessionReceiveWindow",
        &["quic-session-receive-window"],
        Number,
        "QUIC: 连接接收窗口",
    ),
    e(
        "streamReceiveWindow",
        &["stream-receive-window"],
        Number,
        "流接收窗口",
    ),
    e(
        "insecureConcurrency",
        &["insecure-concurrency"],
        Number,
        "不安全并发数",
    ),
    e(
        "initialConnectionWindow",
        &["initial-connection-receive-window"],
        Number,
        "连接初始接收窗口",
    ),
    e(
        "maxConnectionWindow",
        &["max-connection-receive-window"],
        Number,
        "连接最大接收窗口",
    ),
    e(
        "disableMtuDiscovery",
        &["disable-mtu-discovery"],
        Toggle,
        "禁用 MTU 探测",
    ),
    e("udpMtu", &["udp-mtu"], Number, "UDP MTU"),
    e("realm", &["realm-opts", "enable"], Toggle, "Realm"),
    f(
        "realmServerUrl",
        &["realm-opts", "server-url"],
        Text,
        "Realm Server URL",
    ),
    f(
        "realmToken",
        &["realm-opts", "token"],
        Secret,
        "Realm: 令牌",
    ),
    f("realmId", &["realm-opts", "realm-id"], Text, "Realm ID"),
    e(
        "realmStunServers",
        &["realm-opts", "stun-servers"],
        List,
        "Realm STUN Servers",
    ),
    e("realmSni", &["realm-opts", "sni"], Text, "Realm SNI"),
    e("realmAlpn", &["realm-opts", "alpn"], List, "Realm ALPN"),
    e(
        "realmSkipCertVerify",
        &["realm-opts", "skip-cert-verify"],
        Toggle,
        "Realm: 跳过证书验证",
    ),
    e(
        "realmFingerprint",
        &["realm-opts", "fingerprint"],
        Text,
        "Realm: 证书指纹",
    ),
    e(
        "realmCertificate",
        &["realm-opts", "certificate"],
        Certificate,
        "Realm: 客户端证书",
    ),
    e(
        "realmPrivateKey",
        &["realm-opts", "private-key"],
        PrivateKey,
        "Realm: 客户端私钥",
    ),
    e(
        "realmNameCertVerify",
        &["realm-opts", "name-cert-verify"],
        Text,
        "Realm: 证书校验名称",
    ),
    e(
        "idleSessionCheckInterval",
        &["idle-session-check-interval"],
        Number,
        "空闲会话检查间隔（秒）",
    ),
    e(
        "idleSessionTimeout",
        &["idle-session-timeout"],
        Number,
        "空闲会话超时（秒）",
    ),
    e(
        "minIdleSession",
        &["min-idle-session"],
        Number,
        "最少空闲会话数",
    ),
    e("clientMetadata", &["client-metadata"], Text, "客户端元数据"),
    e("disableReuse", &["disable-reuse"], Toggle, "禁用连接复用"),
    e("portRange", &["port-range"], Text, "端口范围"),
    e("multiplexing", &["multiplexing"], Choice, "多路复用"),
    e("handshakeMode", &["handshake-mode"], Choice, "握手模式"),
    e("trafficPattern", &["traffic-pattern"], Text, "流量模式"),
    e("hostKey", &["host-key"], List, "主机密钥"),
    e(
        "hostKeyAlgorithms",
        &["host-key-algorithms"],
        List,
        "主机密钥算法",
    ),
    e("gostForward", &["forward"], Toggle, "转发"),
    e("gostMux", &["mux"], Toggle, "Mux"),
    e(
        "targetRematchName",
        &["target-rematch-name"],
        Text,
        "重匹配名称",
    ),
    e("targetSubRule", &["target-sub-rule"], Text, "子规则"),
    f("ip", &["ip"], Text, "IPv4"),
    f("ipv6", &["ipv6"], Text, "IPv6"),
    f("dns", &["dns"], List, "DNS"),
    f(
        "remoteDnsResolve",
        &["remote-dns-resolve"],
        Toggle,
        "远程 DNS 解析",
    ),
    f("mtu", &["mtu"], Number, "MTU"),
    e(
        "persistentKeepalive",
        &["persistent-keepalive"],
        Number,
        "持久保活（秒）",
    ),
    e(
        "refreshServerIpInterval",
        &["refresh-server-ip-interval"],
        Number,
        "服务器 IP 刷新间隔（秒）",
    ),
    e(
        "ipStackCongestion",
        &["ip-stack", "congestion-controller"],
        Choice,
        "IP Stack: 拥塞控制",
    ),
    e("amneziaWg", &["amnezia-wg-option"], MapKind, "AmneziaWG"),
    e("keyDirection", &["key-direction"], Choice, "密钥方向"),
    e("compLzo", &["comp-lzo"], Choice, "Comp-LZO"),
    e("dataCiphers", &["data-ciphers"], List, "数据加密算法"),
    e(
        "dataCiphersFallback",
        &["data-ciphers-fallback"],
        Choice,
        "备用数据加密算法",
    ),
    e("ping", &["ping"], Number, "Ping 间隔（秒）"),
    e(
        "pingRestart",
        &["ping-restart"],
        Number,
        "Ping 超时重启（秒）",
    ),
    e("tranWindow", &["tran-window"], Number, "密钥过渡时间（秒）"),
    e("peerInfo", &["peer-info"], MapKind, "对端信息"),
    f("tfo", &["tfo"], Toggle, "TCP Fast Open"),
    f("mptcp", &["mptcp"], Toggle, "MPTCP"),
    f("interfaceName", &["interface-name"], Text, "网卡名称"),
    f("routingMark", &["routing-mark"], Number, "路由标记"),
    f("ipVersion", &["ip-version"], Choice, "IP 版本"),
    e("smux", &["smux", "enabled"], Toggle, "smux"),
    e("smuxProtocol", &["smux", "protocol"], Choice, "smux: 协议"),
    e(
        "smuxMaxConnections",
        &["smux", "max-connections"],
        Number,
        "smux: 最大连接数",
    ),
    e(
        "smuxMinStreams",
        &["smux", "min-streams"],
        Number,
        "smux: 最少流数",
    ),
    e(
        "smuxMaxStreams",
        &["smux", "max-streams"],
        Number,
        "smux: 最大流数",
    ),
    e("smuxPadding", &["smux", "padding"], Toggle, "smux: 填充"),
    e("smuxOnlyTcp", &["smux", "only-tcp"], Toggle, "smux: 仅 TCP"),
    e(
        "smuxStatistic",
        &["smux", "statistic"],
        Toggle,
        "smux: 统计",
    ),
    e(
        "smuxBrutal",
        &["smux", "brutal-opts", "enabled"],
        Toggle,
        "Brutal",
    ),
    f(
        "smuxBrutalUp",
        &["smux", "brutal-opts", "up"],
        Text,
        "Brutal: 上行带宽",
    ),
    f(
        "smuxBrutalDown",
        &["smux", "brutal-opts", "down"],
        Text,
        "Brutal: 下行带宽",
    ),
];

/// `_buildEasyTierSection`: the 网络 section an easytier proxy shows in place of 服务器 / 端口.
pub const EASYTIER: &[Field] = &[
    f("networkName", &["network-name"], Text, "网络名称"),
    f("networkSecret", &["network-secret"], Secret, "网络密码"),
    f("peers", &["peers"], List, "初始节点"),
    f("virtualIpv4", &["ipv4"], Text, "虚拟 IPv4"),
    f("hostname", &["hostname"], Text, "主机名"),
    f("exitNodes", &["exit-nodes"], List, "出口节点"),
];

pub fn field(name: &str) -> Option<&'static Field> {
    FIELDS.iter().chain(EASYTIER).find(|f| f.name == name)
}

fn fields_named(names: &[&str]) -> Vec<&'static Field> {
    names.iter().filter_map(|n| field(n)).collect()
}

/// `customProxyTypes`, in `adapter.ParseProxy`'s order.
pub const TYPES: &[&str] = &[
    "ss",
    "ssr",
    "socks5",
    "http",
    "vmess",
    "vless",
    "snell",
    "trojan",
    "hysteria",
    "hysteria2",
    "wireguard",
    "tuic",
    "shadowquic",
    "gost-relay",
    "direct",
    "dns",
    "reject",
    "rematch",
    "ssh",
    "mieru",
    "anytls",
    "naive",
    "sudoku",
    "masque",
    "trusttunnel",
    "openvpn",
    "zerotier",
    "easytier",
];

const SS_CIPHERS: &[&str] = &[
    "aes-128-gcm",
    "aes-192-gcm",
    "aes-256-gcm",
    "chacha20-ietf-poly1305",
    "xchacha20-ietf-poly1305",
    "2022-blake3-aes-128-gcm",
    "2022-blake3-aes-256-gcm",
    "2022-blake3-chacha20-poly1305",
    "aes-128-ctr",
    "aes-192-ctr",
    "aes-256-ctr",
    "aes-128-cfb",
    "aes-192-cfb",
    "aes-256-cfb",
    "rc4-md5",
    "chacha20-ietf",
    "xchacha20",
    "chacha20",
    "none",
];

const SSR_CIPHERS: &[&str] = &[
    "aes-128-ctr",
    "aes-192-ctr",
    "aes-256-ctr",
    "aes-128-cfb",
    "aes-192-cfb",
    "aes-256-cfb",
    "rc4-md5",
    "chacha20-ietf",
    "xchacha20",
    "chacha20",
    "none",
];

const OPENVPN_CIPHERS: &[&str] = &[
    "AES-128-GCM",
    "AES-192-GCM",
    "AES-256-GCM",
    "AES-128-CBC",
    "AES-192-CBC",
    "AES-256-CBC",
    "CHACHA20-POLY1305",
];

const MULTIPLEXING_LEVELS: &[&str] = &[
    "MULTIPLEXING_DEFAULT",
    "MULTIPLEXING_OFF",
    "MULTIPLEXING_LOW",
    "MULTIPLEXING_MIDDLE",
    "MULTIPLEXING_HIGH",
];

const HANDSHAKE_MODES: &[&str] = &[
    "HANDSHAKE_DEFAULT",
    "HANDSHAKE_STANDARD",
    "HANDSHAKE_NO_WAIT",
];

const CERT_PINNING_TYPES: &[&str] = &[
    "socks5",
    "http",
    "vmess",
    "vless",
    "trojan",
    "anytls",
    "hysteria",
    "hysteria2",
    "tuic",
    "gost-relay",
];

const ECH_TYPES: &[&str] = &[
    "vmess",
    "vless",
    "trojan",
    "anytls",
    "hysteria",
    "hysteria2",
    "tuic",
    "naive",
];

const TLS_COVER_TYPES: &[&str] = &["vmess", "vless", "trojan", "anytls"];

/// The Core takes `smux` on any type; only these have servers that speak it.
const SMUX_TYPES: &[&str] = &["ss", "vmess", "vless", "trojan"];

const WEBSOCKET_PLUGIN_KEYS: &[&str] = &[
    "mode",
    "host",
    "path",
    "tls",
    "mux",
    "skip-cert-verify",
    "fingerprint",
    "certificate",
    "private-key",
    "name-cert-verify",
    "headers",
    "ech-opts",
];

/// `reservedCustomProxyNames`.
pub const RESERVED_NAMES: &[&str] = &[
    "DIRECT",
    "REJECT",
    "REJECT-DROP",
    "COMPATIBLE",
    "PASS",
    "PASS-RULE",
    "GLOBAL",
];

pub fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// mihomo matches struct keys in any case (`_keyIn`).
fn key_in<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a String> {
    if let Some((k, _)) = map.get_key_value(key) {
        return Some(k);
    }
    let lower = key.to_lowercase();
    map.keys().find(|k| k.to_lowercase() == lower)
}

fn is_empty_value(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Object(m) => m.is_empty(),
        _ => false,
    }
}

/// `_withPath`: an empty value drops the key, and any map it leaves empty.
pub fn with_path(
    map: &Map<String, Value>,
    path: &[&str],
    value: Option<Value>,
) -> Map<String, Value> {
    let Some((key, rest)) = path.split_first() else {
        return map.clone();
    };
    let mut next = map.clone();
    let existing = key_in(&next, key)
        .cloned()
        .unwrap_or_else(|| key.to_string());
    let child = if rest.is_empty() {
        value
    } else {
        let inner = next
            .get(&existing)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        Some(Value::Object(with_path(&inner, rest, value)))
    };
    match child {
        Some(v) if !is_empty_value(&v) => {
            next.insert(existing, v);
        }
        _ => {
            next.remove(&existing);
        }
    }
    next
}

pub fn value_at<'a>(map: &'a Map<String, Value>, path: &[&str]) -> Option<&'a Value> {
    let (key, rest) = path.split_first()?;
    let v = map.get(key_in(map, key)?)?;
    if rest.is_empty() {
        return (!v.is_null()).then_some(v);
    }
    value_at(v.as_object()?, rest)
}

impl CustomProxy {
    pub fn new(id: String, definition: Map<String, Value>) -> Self {
        CustomProxy {
            id,
            definition: Value::Object(definition),
            ..Default::default()
        }
    }

    pub fn map(&self) -> Map<String, Value> {
        self.definition.as_object().cloned().unwrap_or_default()
    }

    fn get(&self, key: &str) -> Option<&Value> {
        self.definition.get(key).filter(|v| !v.is_null())
    }

    pub fn name(&self) -> String {
        self.get("name").map(text_of).unwrap_or_default()
    }

    pub fn kind(&self) -> String {
        self.get("type").map(text_of).unwrap_or_default()
    }

    pub fn server(&self) -> Option<String> {
        self.get("server").map(text_of)
    }

    pub fn port(&self) -> Option<i64> {
        match self.get("port")? {
            Value::Number(n) => n.as_i64(),
            other => text_of(other).trim().parse().ok(),
        }
    }

    pub fn search_text(&self) -> String {
        let mut parts = vec![self.name(), self.kind()];
        parts.extend(self.server());
        parts.join("\n")
    }

    pub fn value_of(&self, field: &Field) -> Option<&Value> {
        value_at(self.definition.as_object()?, field.path)
    }

    fn value_text(&self, field: &Field) -> Option<String> {
        self.value_of(field).map(text_of)
    }

    pub fn required_keys(&self) -> &'static [&'static str] {
        match self.kind().as_str() {
            "ss" => &["server", "port", "password", "cipher"],
            "ssr" => &["server", "port", "password", "cipher", "obfs", "protocol"],
            "vmess" => &["server", "port", "uuid", "alterId", "cipher"],
            "vless" => &["server", "port", "uuid"],
            "snell" => &["server", "port", "psk"],
            "trojan" | "anytls" => &["server", "port", "password"],
            "hysteria" => &["server", "up", "down"],
            "hysteria2" => &["server"],
            "wireguard" => &["private-key"],
            "ssh" => &["server", "port", "username"],
            "mieru" => &["server", "transport", "username", "password"],
            "sudoku" => &["server", "port", "key"],
            "masque" => &["server", "port", "private-key", "public-key"],
            "openvpn" => &["server", "port", "ca"],
            "zerotier" => &["network"],
            "socks5" | "http" | "tuic" | "shadowquic" | "gost-relay" | "naive" | "trusttunnel" => {
                &["server", "port"]
            }
            _ => &[],
        }
    }

    pub fn is_required(&self, key: &str) -> bool {
        self.required_keys().contains(&key)
    }

    /// The rows the form always shows: the credentials and the required keys.
    pub fn fields(&self) -> Vec<&'static Field> {
        fields_named(match self.kind().as_str() {
            "ss" => &["cipher", "password"],
            "ssr" => &["cipher", "protocol", "obfs", "password"],
            "vmess" => &["cipher", "alterId", "uuid"],
            "vless" => &["uuid"],
            "tuic" => &["uuid", "password"],
            "trojan" | "anytls" | "hysteria2" => &["password"],
            "hysteria" => &["up", "down", "authStr"],
            "snell" => &["psk"],
            "sudoku" => &["key"],
            "wireguard" | "masque" => &["privateKey", "publicKey"],
            "mieru" => &["transport", "username", "password"],
            "socks5" | "http" | "ssh" | "shadowquic" | "trusttunnel" | "gost-relay" | "naive" => {
                &["username", "password"]
            }
            "openvpn" => &["ca", "username", "password"],
            _ => &[],
        })
    }

    /// The keys the form adds one at a time.
    pub fn options(&self) -> Vec<&'static Field> {
        let fields = self.fields();
        FIELDS
            .iter()
            .filter(|f| !fields.contains(f) && self.offers(f))
            .collect()
    }

    fn uses_network(&self, network: &str) -> bool {
        let net = field("network").unwrap();
        self.value_text(net).as_deref() == Some(network) && self.choices(net).contains(&network)
    }

    fn is_on(&self, name: &str) -> bool {
        self.value_of(field_ref(name)) == Some(&Value::Bool(true))
    }

    fn has(&self, name: &str) -> bool {
        self.value_of(field_ref(name)).is_some()
    }

    fn text_at(&self, name: &str) -> Option<String> {
        self.value_text(field_ref(name))
    }

    fn uses_obfs(&self, t: &str, modes: &[&str]) -> bool {
        t == "snell"
            && self
                .text_at("obfsMode")
                .is_some_and(|m| modes.contains(&m.as_str()))
    }

    fn uses_smux(&self, t: &str) -> bool {
        SMUX_TYPES.contains(&t) && self.is_on("smux")
    }

    fn reads_plugin_option(&self, field: &Field, t: &str) -> bool {
        t == "ss" && self.plugin_reads(field.path[1])
    }

    fn plugin_reads(&self, key: &str) -> bool {
        let plugin = self.text_at("plugin").unwrap_or_default();
        let keys: &[&str] = match plugin.as_str() {
            "obfs" => &["mode", "host"],
            "v2ray-plugin" if key.starts_with("v2ray-http-upgrade") => return true,
            "gost-plugin" if key == "ech-opts" => return self.is_on("pluginTls"),
            "v2ray-plugin" | "gost-plugin" => WEBSOCKET_PLUGIN_KEYS,
            "kcptun" => &["mode", "key", "crypt"],
            "shadow-tls" => &[
                "host",
                "password",
                "version",
                "skip-cert-verify",
                "fingerprint",
                "certificate",
                "private-key",
                "name-cert-verify",
                "alpn",
            ],
            "restls" => &[
                "host",
                "password",
                "version-hint",
                "restls-script",
                "skip-cert-verify",
            ],
            "jls" => &["host", "username", "password", "alpn"],
            _ => &[],
        };
        keys.contains(&key)
    }

    fn offers(&self, field: &Field) -> bool {
        let t = self.kind();
        let t = t.as_str();
        self.offers_protocol_key(field, t)
            .or_else(|| self.offers_transport_key(field, t))
            .or_else(|| self.offers_tls_key(field, t))
            .or_else(|| self.offers_obfuscation_key(field, t))
            .or_else(|| self.offers_quic_key(field, t))
            .or_else(|| self.offers_connection_key(field, t))
            .unwrap_or(false)
    }

    /// `_offersProtocolKey`: what one type reads of its own.
    fn offers_protocol_key(&self, field: &Field, t: &str) -> Option<bool> {
        Some(match field.name {
            "cipher"
            | "openVpnProto"
            | "openVpnAuth"
            | "keyDirection"
            | "compLzo"
            | "dataCiphers"
            | "dataCiphersFallback"
            | "ping"
            | "pingRestart"
            | "tranWindow"
            | "openVpnCert"
            | "openVpnKey"
            | "tlsAuth"
            | "tlsCrypt"
            | "tlsCryptV2"
            | "peerInfo" => t == "openvpn",
            "token"
            | "serverIp"
            | "disableSni"
            | "heartbeatInterval"
            | "requestTimeout"
            | "maxUdpRelayPacketSize" => t == "tuic",
            "hysteriaAuth" | "upSpeed" | "downSpeed" | "obfsProtocol" => t == "hysteria",
            "userkey" | "reuse" | "snellMode" => t == "snell",
            "sshPrivateKey" | "privateKeyPassphrase" => t == "ssh",
            "preSharedKey" => t == "wireguard",
            "obfs" => t == "hysteria2",
            "up" | "down" => t == "hysteria2" || t == "shadowquic",
            "obfsPassword" => t == "hysteria2" && self.has("obfs"),
            "obfsMinPacketSize" | "obfsMaxPacketSize" => {
                t == "hysteria2" && self.text_at("obfs").as_deref() == Some("gecko")
            }
            "protocol" | "obfsSecret" => t == "hysteria",
            "flow" | "encryption" => t == "vless",
            "packetEncoding" | "xudp" | "packetAddr" => t == "vmess" || t == "vless",
            "globalPadding" | "authenticatedLength" => t == "vmess",
            "idleSessionCheckInterval"
            | "idleSessionTimeout"
            | "minIdleSession"
            | "clientMetadata"
            | "disableReuse" => t == "anytls",
            "portRange" | "multiplexing" | "handshakeMode" | "trafficPattern" => t == "mieru",
            "hostKey" | "hostKeyAlgorithms" => t == "ssh",
            "gostForward" | "gostMux" => t == "gost-relay",
            "targetRematchName" | "targetSubRule" => t == "rematch",
            _ => return None,
        })
    }

    fn offers_transport_key(&self, field: &Field, t: &str) -> Option<bool> {
        Some(match field.name {
            "network" => !self.choices(field).is_empty(),
            "wsPath"
            | "wsHost"
            | "wsHeaders"
            | "wsMaxEarlyData"
            | "wsEarlyDataHeaderName"
            | "wsHttpUpgrade" => self.uses_network("ws"),
            "wsHttpUpgradeFastOpen" => self.uses_network("ws") && self.is_on("wsHttpUpgrade"),
            "httpMethod" | "httpPath" | "httpHost" | "httpHeaders" => self.uses_network("http"),
            "h2Host" | "h2Path" => self.uses_network("h2"),
            _ if field.path[0] == "grpc-opts" => self.uses_network("grpc"),
            _ if field.path[0] == "xhttp-opts" => self.uses_network("xhttp"),
            "masqueNetwork" | "masqueUri" => t == "masque",
            "mkcpSeed" | "mkcpHeader" => self.uses_network("mkcp"),
            "mekyaUrl" => self.uses_network("mekya"),
            "headers" => t == "http" || t == "naive",
            _ => return None,
        })
    }

    fn offers_tls_key(&self, field: &Field, t: &str) -> Option<bool> {
        let any = |types: &[&str]| types.contains(&t);
        Some(match field.name {
            "tls" => any(&["socks5", "http", "vmess", "vless", "gost-relay"]),
            "sni" => any(&[
                "naive",
                "http",
                "trojan",
                "hysteria",
                "hysteria2",
                "tuic",
                "shadowquic",
                "gost-relay",
                "anytls",
                "masque",
                "trusttunnel",
            ]),
            "servername" => t == "vmess" || t == "vless",
            "alpn" => any(&[
                "vmess",
                "vless",
                "trojan",
                "hysteria",
                "hysteria2",
                "tuic",
                "shadowquic",
                "anytls",
                "trusttunnel",
            ]),
            "skipCertVerify" => any(&[
                "naive",
                "socks5",
                "http",
                "vmess",
                "vless",
                "trojan",
                "hysteria",
                "hysteria2",
                "tuic",
                "gost-relay",
                "anytls",
                "masque",
                "trusttunnel",
            ]),
            "fingerprint" | "nameCertVerify" => t == "naive" || any(CERT_PINNING_TYPES),
            "certificate" | "clientPrivateKey" => any(CERT_PINNING_TYPES),
            "ech" => any(ECH_TYPES),
            "echConfig" | "echQueryServerName" => any(ECH_TYPES) && self.is_on("ech"),
            "shadowTlsPassword" | "shadowTlsVersion" | "jlsUsername" | "jlsPassword" => {
                any(TLS_COVER_TYPES)
            }
            "clientFingerprint" => any(&[
                "ss",
                "vmess",
                "vless",
                "snell",
                "trojan",
                "gost-relay",
                "anytls",
                "trusttunnel",
            ]),
            "realityPublicKey" | "realityShortId" | "realityMlkem" => {
                any(&["vmess", "vless", "trojan"])
            }
            _ => return None,
        })
    }

    fn offers_obfuscation_key(&self, field: &Field, t: &str) -> Option<bool> {
        Some(match field.name {
            "plugin" => t == "ss",
            "udpOverTcp" => t == "ss" || t == "naive",
            "udpOverTcpVersion" => (t == "ss" || t == "naive") && self.is_on("udpOverTcp"),
            "trojanSs" => t == "trojan",
            "trojanSsMethod" | "trojanSsPassword" => t == "trojan" && self.is_on("trojanSs"),
            "pluginHttpUpgradeFastOpen" => {
                self.reads_plugin_option(field, t) && self.is_on("pluginHttpUpgrade")
            }
            "pluginEchConfig" | "pluginEchQueryServerName" => {
                self.reads_plugin_option(field, t) && self.is_on("pluginEch")
            }
            _ if field.path[0] == "plugin-opts" => self.reads_plugin_option(field, t),
            "protocolParam" | "obfsParam" => t == "ssr",
            "obfsMode" | "obfsHost" | "version" => t == "snell",
            "obfsOptsUsername" => self.uses_obfs(t, &["jls"]),
            "obfsOptsPassword" | "obfsOptsAlpn" => self.uses_obfs(t, &["shadow-tls", "jls"]),
            "obfsOptsVersion"
            | "obfsOptsFingerprint"
            | "obfsOptsCertificate"
            | "obfsOptsPrivateKey"
            | "obfsOptsNameCertVerify"
            | "obfsOptsSkipCertVerify" => self.uses_obfs(t, &["shadow-tls"]),
            _ => return None,
        })
    }

    fn offers_quic_key(&self, field: &Field, t: &str) -> Option<bool> {
        let any = |types: &[&str]| types.contains(&t);
        Some(match field.name {
            "quic" | "streamReceiveWindow" | "insecureConcurrency" => t == "naive",
            "quicCongestionControl" | "quicSessionReceiveWindow" => {
                t == "naive" && self.is_on("quic")
            }
            "ports" | "hopInterval" => t == "hysteria" || t == "hysteria2",
            "congestionController" => any(&["tuic", "shadowquic", "masque", "trusttunnel"]),
            "udpRelayMode" => t == "tuic",
            "cwnd" | "bbrProfile" => any(&["hysteria2", "tuic", "shadowquic", "masque"]),
            "udpOverStream" | "maxOpenStreams" | "maxDatagramFrameSize" => {
                t == "tuic" || t == "shadowquic"
            }
            "udpOverStreamVersion" => t == "tuic" && self.is_on("udpOverStream"),
            "fastOpen" => t == "tuic" || t == "hysteria",
            "recvWindowConn" | "recvWindow" | "disableMtuDiscovery" => {
                any(&["hysteria", "tuic", "shadowquic"])
            }
            "handshakeTimeout" => any(&["hysteria2", "masque", "openvpn"]),
            "handshakeOnly" => t == "masque",
            "keepAliveInterval" | "quicVersions" => t == "shadowquic",
            "initialStreamWindow"
            | "maxStreamWindow"
            | "initialConnectionWindow"
            | "maxConnectionWindow"
            | "udpMtu"
            | "realm" => t == "hysteria2",
            _ if field.path[0] == "realm-opts" => t == "hysteria2" && self.is_on("realm"),
            _ => return None,
        })
    }

    fn offers_connection_key(&self, field: &Field, t: &str) -> Option<bool> {
        let any = |types: &[&str]| types.contains(&t);
        Some(match field.name {
            "ip" | "ipv6" => t == "wireguard" || t == "masque",
            "dns" | "remoteDnsResolve" | "mtu" | "ipStackCongestion" => {
                any(&["wireguard", "masque", "openvpn"])
            }
            "persistentKeepalive" | "refreshServerIpInterval" | "amneziaWg" => t == "wireguard",
            "smux" => SMUX_TYPES.contains(&t),
            "smuxBrutalUp" | "smuxBrutalDown" => self.uses_smux(t) && self.is_on("smuxBrutal"),
            _ if field.path[0] == "smux" => self.uses_smux(t),
            "tfo" | "mptcp" => !any(&[
                "dns",
                "reject",
                "rematch",
                "hysteria",
                "hysteria2",
                "tuic",
                "wireguard",
                "shadowquic",
                "masque",
                "zerotier",
                "easytier",
            ]),
            "interfaceName" | "routingMark" | "ipVersion" => !any(&["dns", "reject", "rematch"]),
            _ => return None,
        })
    }

    /// `choicesOf`: the values the Core accepts, in the form's order.
    pub fn choices(&self, field: &Field) -> Vec<&'static str> {
        let t = self.kind();
        let list: &[&str] = match (field.name, t.as_str()) {
            ("cipher", "ss") => SS_CIPHERS,
            ("cipher", "ssr") => SSR_CIPHERS,
            ("cipher", "vmess") => &[
                "auto",
                "aes-128-gcm",
                "chacha20-poly1305",
                "aes-128-cfb",
                "none",
                "zero",
            ],
            ("cipher", "openvpn") => OPENVPN_CIPHERS,
            ("protocol", "ssr") => &[
                "origin",
                "auth_sha1_v4",
                "auth_aes128_md5",
                "auth_aes128_sha1",
                "auth_chain_a",
                "auth_chain_b",
            ],
            ("protocol", "hysteria") => &["udp", "wechat-video", "faketcp"],
            ("obfs", "ssr") => &[
                "plain",
                "http_simple",
                "http_post",
                "random_head",
                "tls1.2_ticket_auth",
                "tls1.2_ticket_fastauth",
            ],
            ("obfs", "hysteria2") => &["salamander", "gecko"],
            ("transport", _) => &["TCP", "UDP"],
            ("network", "vmess") => &["tcp", "ws", "http", "h2", "grpc", "mekya", "mkcp"],
            ("network", "vless") => &["tcp", "ws", "http", "h2", "grpc", "xhttp"],
            ("network", "trojan") => &["tcp", "ws", "grpc"],
            ("flow", _) => &["xtls-rprx-vision"],
            ("quicCongestionControl", _) => &["cubic", "bbr", "reno"],
            ("clientFingerprint", _) => &[
                "chrome",
                "firefox",
                "safari",
                "ios",
                "android",
                "edge",
                "360",
                "qq",
                "random",
                "chrome120",
                "firefox120",
                "safari16",
                "none",
            ],
            ("plugin", _) => &[
                "obfs",
                "v2ray-plugin",
                "gost-plugin",
                "shadow-tls",
                "restls",
                "jls",
                "kcptun",
            ],
            ("pluginMode", _) => self.plugin_modes(),
            ("pluginVersionHint", _) => &["tls13", "tls12"],
            ("pluginCrypt", _) => &[
                "aes",
                "aes-128",
                "aes-192",
                "aes-128-gcm",
                "salsa20",
                "blowfish",
                "twofish",
                "cast5",
                "3des",
                "tea",
                "xtea",
                "xor",
                "none",
                "null",
            ],
            ("mkcpHeader", _) => &["none", "srtp", "utp", "wechat-video", "dtls", "wireguard"],
            ("obfsMode", _) => &["http", "tls", "shadow-tls", "restls", "jls"],
            ("congestionController", _) => {
                &["cubic", "new_reno", "bbr", "bbr_meta_v1", "bbr_meta_v2"]
            }
            ("udpRelayMode", _) => &["native", "quic"],
            ("packetEncoding", _) => &["xudp", "packetaddr"],
            ("xhttpMode", _) => &["auto", "stream-one", "stream-up", "packet-up"],
            ("masqueNetwork", _) => &["h2", "h3-l4proxy"],
            ("trojanSsMethod", _) => &["aes-128-gcm", "aes-256-gcm", "chacha20-ietf-poly1305"],
            ("snellMode", _) => &["default", "unshaped", "unsafe-raw"],
            ("bbrProfile", _) => &["standard", "conservative", "aggressive"],
            ("multiplexing", _) => MULTIPLEXING_LEVELS,
            ("handshakeMode", _) => HANDSHAKE_MODES,
            ("ipStackCongestion", _) => &["cubic", "reno", "bbr"],
            ("openVpnProto", _) => &["udp", "tcp"],
            ("openVpnAuth", _) => &["SHA256", "SHA1", "SHA384", "SHA512", "MD5"],
            ("keyDirection", _) => &["0", "1"],
            ("compLzo", _) => &["no", "yes", "adaptive"],
            ("dataCiphersFallback", _) => OPENVPN_CIPHERS,
            ("smuxProtocol", _) => &["h2mux", "smux", "yamux"],
            ("ipVersion", _) => &["dual", "ipv4", "ipv6", "ipv4-prefer", "ipv6-prefer"],
            _ => &[],
        };
        list.to_vec()
    }

    fn plugin_modes(&self) -> &'static [&'static str] {
        match self.text_at("plugin").as_deref() {
            Some("obfs") => &["http", "tls"],
            Some("v2ray-plugin" | "gost-plugin") => &["websocket"],
            Some("kcptun") => &["fast", "fast2", "fast3", "normal", "manual"],
            _ => &[],
        }
    }

    pub fn with_value_at(&self, path: &[&str], value: Option<Value>) -> CustomProxy {
        CustomProxy {
            id: self.id.clone(),
            definition: Value::Object(with_path(&self.map(), path, value)),
            empty_options: self.empty_options.clone(),
        }
    }

    pub fn with_value(&self, key: &str, value: Option<Value>) -> CustomProxy {
        self.with_value_at(&[key], value)
    }

    /// `withField`: also drops the options only the old value made available.
    pub fn with_field(&self, field: &Field, value: Option<Value>) -> CustomProxy {
        let offered = self.options();
        let mut next = self.with_value_at(field.path, value);
        let still = next.options();
        for option in offered {
            if !still.contains(&option) {
                next = next.with_value_at(option.path, None);
            }
        }
        if field.name == "plugin" {
            next.with_plugin_mode()
        } else {
            next
        }
    }

    /// The Core refuses obfs, v2ray-plugin and gost-plugin without a known mode.
    fn with_plugin_mode(self) -> CustomProxy {
        let mode = field_ref("pluginMode");
        let modes = self.choices(mode);
        let known = self
            .value_text(mode)
            .is_some_and(|m| modes.contains(&m.as_str()));
        match modes.first() {
            Some(first) if !known => self.with_field(mode, Some((*first).into())),
            _ => self,
        }
    }

    fn readers(&self) -> Vec<&'static Field> {
        let mut all = self.fields();
        all.extend(self.options());
        all
    }

    /// `withType`: keeps the values the new type reads alike, fills the usual defaults.
    pub fn with_type(&self, kind: &str) -> CustomProxy {
        if kind == self.kind() {
            return self.clone();
        }
        let mut next = self.with_value("type", Some(kind.into()));
        let readers = [self.readers(), next.readers()];
        for field in FIELDS {
            let Some(value) = next.value_of(field).cloned() else {
                continue;
            };
            if !judges_key(field, &readers) {
                continue;
            }
            let choices = next.choices(field);
            let read = next.fields().contains(&field) || next.options().contains(&field);
            let alike = self.choices(field) == choices
                || value.as_str().is_some_and(|v| choices.contains(&v));
            if !(read && alike) {
                next = next.with_field(field, None);
            }
        }
        let defaults: &[(&str, Value)] = &match kind {
            "vmess" => vec![("cipher", Value::from("auto")), ("alterId", Value::from(0))],
            "mieru" => vec![("transport", Value::from("TCP"))],
            _ => vec![],
        };
        for (name, value) in defaults {
            let f = field_ref(name);
            if next.value_of(f).is_none() {
                next = next.with_field(f, Some(value.clone()));
            }
        }
        next
    }

    pub fn strings_of(&self, path: &[&str]) -> Vec<String> {
        match self.definition.as_object().and_then(|m| value_at(m, path)) {
            Some(Value::Array(items)) => items.iter().map(text_of).collect(),
            Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
            _ => Vec::new(),
        }
    }

    /// `stringMapOf`: the map less the keys other fields edit, value lists as one line.
    pub fn string_map_of(&self, field: &Field) -> Vec<(String, String)> {
        let owned = owned_keys_of(field);
        let Some(Value::Object(map)) = self.value_of(field) else {
            return Vec::new();
        };
        map.iter()
            .filter(|(k, v)| !v.is_null() && !owned.contains(&k.to_lowercase()))
            .map(|(k, v)| {
                let text = match v {
                    Value::Array(items) => items.iter().map(text_of).collect::<Vec<_>>().join(", "),
                    other => text_of(other),
                };
                (k.clone(), text)
            })
            .collect()
    }

    /// `withEntries`: an entry left as shown keeps its old value (a list stays a list).
    pub fn with_entries(&self, field: &Field, entries: &[(String, String)]) -> CustomProxy {
        let previous = self
            .value_of(field)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let shown = self.string_map_of(field);
        let owned = owned_keys_of(field);
        let lists = field.name == "httpHeaders";
        let mut next = Map::new();
        for (k, v) in &previous {
            if owned.contains(&k.to_lowercase()) {
                next.insert(k.clone(), v.clone());
            }
        }
        for (k, v) in entries {
            let same = shown.iter().any(|(sk, sv)| sk == k && sv == v);
            let value = match previous.get(k) {
                Some(old) if same => old.clone(),
                _ if lists => Value::Array(vec![v.clone().into()]),
                _ => v.clone().into(),
            };
            next.insert(k.clone(), value);
        }
        self.with_field(field, Some(Value::Object(next)))
    }
}

fn field_ref(name: &str) -> &'static Field {
    field(name).expect("known field")
}

/// `_judgesKey`: of the fields that name one key, the first reader's own judges its value.
fn judges_key(field: &Field, readers: &[Vec<&'static Field>]) -> bool {
    for reader in readers {
        if reader.iter().any(|o| o.path == field.path) {
            return reader.iter().any(|o| o.name == field.name);
        }
    }
    true
}

/// `ownedKeysOf`, lowercased: the keys of the field's map that fields of their own edit.
pub fn owned_keys_of(field: &Field) -> HashSet<String> {
    let n = field.path.len();
    FIELDS
        .iter()
        .filter(|o| o.path.len() == n + 1 && o.path[..n] == *field.path)
        .map(|o| o.path[n].to_lowercase())
        .collect()
}

pub fn is_credential(field: &Field) -> bool {
    matches!(
        field.name,
        "username"
            | "password"
            | "uuid"
            | "psk"
            | "key"
            | "privateKey"
            | "publicKey"
            | "privateKeyPassphrase"
            | "preSharedKey"
            | "authStr"
            | "sshPrivateKey"
            | "token"
            | "hysteriaAuth"
            | "userkey"
            | "openVpnCert"
            | "openVpnKey"
            | "tlsAuth"
            | "tlsCrypt"
            | "tlsCryptV2"
    )
}

pub fn section_of(field: &Field) -> Section {
    if is_credential(field) {
        return Section::Authentication;
    }
    match field.path[0] {
        "grpc-opts" | "xhttp-opts" => return Section::Transport,
        "ech-opts" | "shadow-tls-opts" | "jls-opts" => return Section::Tls,
        "smux" => return Section::Connection,
        _ => {}
    }
    match field.name {
        "network"
        | "flow"
        | "wsPath"
        | "wsHost"
        | "wsHeaders"
        | "wsMaxEarlyData"
        | "wsEarlyDataHeaderName"
        | "wsHttpUpgrade"
        | "wsHttpUpgradeFastOpen"
        | "httpMethod"
        | "httpPath"
        | "httpHost"
        | "httpHeaders"
        | "h2Host"
        | "h2Path"
        | "masqueNetwork"
        | "masqueUri"
        | "mkcpSeed"
        | "mkcpHeader"
        | "mekyaUrl" => Section::Transport,
        "tls" | "sni" | "servername" | "alpn" | "skipCertVerify" | "disableSni" | "fingerprint"
        | "certificate" | "clientPrivateKey" | "nameCertVerify" | "clientFingerprint"
        | "realityPublicKey" | "realityShortId" | "realityMlkem" => Section::Tls,
        "tfo" | "mptcp" | "interfaceName" | "routingMark" | "ipVersion" => Section::Connection,
        _ => Section::Other,
    }
}

pub fn hint_of(field: &Field) -> Option<&'static str> {
    match field.name {
        "up" | "down" => Some("100 Mbps"),
        "ports" => Some("443,8000-9000"),
        "httpMethod" => Some("GET"),
        "networkName" => Some("网络名称"),
        "virtualIpv4" => Some("DHCP"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Issue {
    EmptyName,
    ReservedName(String),
    DuplicateName(String),
    CoreRejected(String),
}

impl Issue {
    pub fn message(&self) -> String {
        match self {
            Issue::EmptyName => "名称为空".into(),
            Issue::ReservedName(n) => format!("{n} 是内置策略名，不能在此使用"),
            Issue::DuplicateName(n) => format!("名称 {n} 已被其他代理或策略组使用"),
            Issue::CoreRejected(m) => format!("内核无法解析该代理：{m}"),
        }
    }

    /// A new form holds these back until the first save.
    pub fn is_incomplete(&self) -> bool {
        matches!(self, Issue::EmptyName | Issue::CoreRejected(_))
    }
}

/// `issues.getMessage`: one alone, else each on its own bulleted line.
pub fn issues_message(issues: &[Issue]) -> String {
    match issues {
        [one] => one.message(),
        _ => issues
            .iter()
            .map(|i| format!("• {}", i.message()))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// `customProxyIssues`.
pub fn issues(
    proxy: &CustomProxy,
    proxies: &[CustomProxy],
    group_names: &BTreeSet<String>,
    core_error: Option<&str>,
) -> Vec<Issue> {
    let name = proxy.name();
    let mut out = Vec::new();
    if name.is_empty() {
        out.push(Issue::EmptyName);
    } else if RESERVED_NAMES.contains(&name.as_str()) {
        out.push(Issue::ReservedName(name));
    } else if group_names.contains(&name)
        || proxies.iter().any(|p| p.id != proxy.id && p.name() == name)
    {
        out.push(Issue::DuplicateName(name));
    }
    if let Some(e) = core_error {
        out.push(Issue::CoreRejected(e.to_string()));
    }
    out
}

/// `importedCustomProxies`: each definition named as its link would be, apart from the
/// names already taken.
pub fn imported(
    definitions: &[Value],
    existing: &[CustomProxy],
    group_names: &BTreeSet<String>,
    mut new_id: impl FnMut() -> String,
) -> Vec<CustomProxy> {
    let mut taken: HashSet<String> = RESERVED_NAMES.iter().map(|s| s.to_string()).collect();
    taken.extend(group_names.iter().cloned());
    taken.extend(existing.iter().map(CustomProxy::name));
    definitions
        .iter()
        .filter_map(Value::as_object)
        .map(|d| {
            let name = crate::profile::free_proxy_name(
                &crate::profile::link_proxy_name(&Value::Object(d.clone())),
                &mut taken,
            );
            let mut d = d.clone();
            d.insert("name".into(), name.into());
            CustomProxy::new(new_id(), d)
        })
        .collect()
}

pub fn search<'a>(proxies: &'a [CustomProxy], query: &str) -> Vec<&'a CustomProxy> {
    proxies
        .iter()
        .filter(|p| crate::proxies::matches(query, &p.search_text()))
        .collect()
}

/// A list field's text: one item per line, commas also split.
pub fn parse_list(text: &str) -> Vec<String> {
    text.split(['\n', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// A map field's text: `key: value` per line; Err names the first line without a key.
pub fn parse_map(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once(':').unwrap_or((line, ""));
        let (k, v) = (k.trim(), v.trim());
        if k.is_empty() {
            return Err(format!("第 {} 行：键不能为空", i + 1));
        }
        out.retain(|(ok, _)| ok != k);
        out.push((k.to_string(), v.to_string()));
    }
    Ok(out)
}

/// What a certificate or key page saves; a single line can be a file path the Core reads.
pub fn pem_value(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.contains('\n') {
        Some(text.into())
    } else {
        Some(trimmed.into())
    }
}

pub fn map_text(entries: &[(String, String)]) -> String {
    entries
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub const NUMBER_DIGITS: usize = 10;

/// A number row's value as FlClash's `digitsOnly` row reads it: digits alone, no sign.
pub fn number_value(text: &str) -> Option<u64> {
    let v = text.trim();
    let digits = v.bytes().all(|b| b.is_ascii_digit());
    if v.is_empty() || v.len() > NUMBER_DIGITS || !digits {
        return None;
    }
    v.parse().ok()
}

/// The open form: the proxy as edited, which options it shows, and what the user revealed.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub proxy: CustomProxy,
    pub is_new: bool,
    pub shown: Vec<&'static str>,
    /// `_untouched`: added without a value and not given one since; only these stay empty.
    pub untouched: HashSet<&'static str>,
    pub revealed: HashSet<String>,
    pub submitted: bool,
    pub core_error: Option<String>,
}

impl Draft {
    pub fn open(proxy: CustomProxy, is_new: bool) -> Self {
        let shown = shown_in(&proxy);
        let untouched = proxy
            .options()
            .into_iter()
            .filter(|f| {
                proxy.empty_options.iter().any(|n| n == f.name) && proxy.value_of(f).is_none()
            })
            .map(|f| f.name)
            .collect();
        Draft {
            proxy,
            is_new,
            shown,
            untouched,
            ..Default::default()
        }
    }

    fn with_shown(&self, mut proxy: CustomProxy, shown: &[&'static str]) -> CustomProxy {
        proxy.empty_options = proxy
            .options()
            .into_iter()
            .filter(|f| shown.contains(&f.name) && self.untouched.contains(f.name))
            .filter(|f| proxy.value_of(f).is_none())
            .map(|f| f.name.to_string())
            .collect();
        proxy
    }

    /// `_syncShown`: an option stays listed while offered and shown, set, or just unlocked.
    fn sync(&mut self, next: CustomProxy, unlocked: &[&'static str]) {
        self.untouched
            .retain(|n| field(n).is_some_and(|f| next.value_of(f).is_none()));
        self.untouched.extend(
            unlocked
                .iter()
                .filter(|n| field(n).is_some_and(|f| next.value_of(f).is_none())),
        );
        let shown: Vec<&'static str> = next
            .options()
            .into_iter()
            .filter(|f| {
                self.shown.contains(&f.name)
                    || unlocked.contains(&f.name)
                    || next.value_of(f).is_some()
            })
            .map(|f| f.name)
            .collect();
        self.proxy = self.with_shown(next, &shown);
        self.shown = shown;
    }

    /// `customProxyProvider`'s listener: an option given a value is no longer untouched.
    pub fn settle(&mut self) {
        let proxy = &self.proxy;
        self.untouched
            .retain(|n| field(n).is_some_and(|f| proxy.value_of(f).is_none()));
    }

    pub fn finished(&self) -> CustomProxy {
        let mut d = self.clone();
        let proxy = &self.proxy;
        d.untouched
            .retain(|n| field(n).is_some_and(|f| proxy.value_of(f).is_none()));
        d.with_shown(proxy.clone(), &self.shown)
    }

    /// `_fillFromLink`: the form takes `definition`, keeping the shown options that stay empty.
    pub fn fill(&mut self, definition: Map<String, Value>) {
        let current = &self.proxy;
        let kept: Vec<&'static str> = self
            .shown
            .iter()
            .copied()
            .filter(|n| field(n).is_some_and(|f| current.value_of(f).is_none()))
            .collect();
        let next = CustomProxy::new(current.id.clone(), definition);
        let next = self.with_shown(next, &kept);
        self.shown = shown_in(&next);
        self.proxy = next;
    }

    pub fn set_option(&mut self, field: &Field, value: Option<Value>) {
        let offered: Vec<_> = self.proxy.options().iter().map(|f| f.name).collect();
        let next = self.proxy.with_field(field, value);
        let unlocked: Vec<_> = next
            .options()
            .iter()
            .filter(|f| !f.on_demand)
            .map(|f| f.name)
            .filter(|n| !offered.contains(n))
            .collect();
        self.sync(next, &unlocked);
    }

    pub fn set_type(&mut self, kind: &str) {
        let next = self.proxy.with_type(kind);
        self.sync(next, &[]);
    }

    /// `_handleAddedOption`: a toggle starts on, a choice at its first value.
    pub fn add_option(&mut self, field: &'static Field) {
        let initial = match field.kind {
            Kind::Toggle => Some(Value::Bool(true)),
            Kind::Choice => self.proxy.choices(field).first().map(|c| (*c).into()),
            _ => None,
        };
        let value = self.proxy.value_of(field).cloned().or(initial);
        if !self.shown.contains(&field.name) {
            self.shown.push(field.name);
        }
        if value.is_none() {
            self.untouched.insert(field.name);
        }
        self.set_option(field, value);
    }

    pub fn remove_option(&mut self, field: &Field) {
        self.shown.retain(|n| *n != field.name);
        self.set_option(field, None);
    }

    /// The options not listed yet, by section.
    pub fn addable(&self) -> Vec<(Section, &'static Field)> {
        let mut out: Vec<_> = self
            .proxy
            .options()
            .into_iter()
            .filter(|f| !self.shown.contains(&f.name))
            .map(|f| (section_of(f), f))
            .collect();
        out.sort_by_key(|(s, _)| *s);
        out
    }

    pub fn listed(&self) -> Vec<&'static Field> {
        self.proxy
            .options()
            .into_iter()
            .filter(|f| self.shown.contains(&f.name))
            .collect()
    }

    pub fn issues(&self, proxies: &[CustomProxy], group_names: &BTreeSet<String>) -> Vec<Issue> {
        issues(
            &self.proxy,
            proxies,
            group_names,
            self.core_error.as_deref(),
        )
        .into_iter()
        .filter(|i| !self.is_new || self.submitted || !i.is_incomplete())
        .collect()
    }
}

fn shown_in(proxy: &CustomProxy) -> Vec<&'static str> {
    proxy
        .options()
        .into_iter()
        .filter(|f| proxy.value_of(f).is_some() || proxy.empty_options.iter().any(|n| n == f.name))
        .map(|f| f.name)
        .collect()
}

/// What a row shows for a field: its value, masked when secret, or the hint.
pub fn shown_value(proxy: &CustomProxy, field: &Field, revealed: bool) -> String {
    let required = || {
        if proxy.is_required(&field.path.join(".")) {
            "必填"
        } else {
            "可选"
        }
    };
    let count = |n: usize| crate::overrides::count(n);
    match field.kind {
        Kind::List => count(proxy.strings_of(field.path).len()),
        Kind::Map => count(proxy.string_map_of(field).len()),
        Kind::Toggle => String::new(),
        Kind::Certificate | Kind::PrivateKey => match proxy.value_of(field).map(text_of) {
            Some(v) if !v.trim().is_empty() => "已设置".into(),
            _ => hint_of(field).unwrap_or_else(required).to_string(),
        },
        _ => match proxy.value_of(field).map(text_of) {
            Some(v) if field.kind == Kind::Secret && !revealed => {
                "•".repeat(v.chars().count().clamp(6, 12))
            }
            Some(v) => v,
            None => hint_of(field).unwrap_or_else(required).to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    use std::path::Path;

    fn proxy(v: Value) -> CustomProxy {
        CustomProxy {
            id: "1".into(),
            definition: v,
            ..Default::default()
        }
    }

    fn names(fields: &[&Field]) -> Vec<&'static str> {
        fields.iter().map(|f| f.name).collect()
    }

    #[test]
    fn added_options_without_a_value_are_kept_empty() {
        let mut d = Draft::open(proxy(json!({"name": "a", "type": "vmess"})), true);
        let sni = field("interfaceName").unwrap();
        let tls = field("tls").unwrap();
        d.add_option(sni);
        d.add_option(tls);
        let saved = d.finished();
        assert_eq!(saved.empty_options, ["interfaceName"]);
        assert!(saved.value_of(sni).is_none());
        let reopened = Draft::open(saved.clone(), false);
        assert!(reopened.shown.contains(&"interfaceName"));
        assert!(reopened.untouched.contains("interfaceName"));
        let mut d = reopened;
        d.set_option(sni, Some("wlan0".into()));
        assert!(d.finished().empty_options.is_empty());
        d.set_option(sni, None);
        assert!(
            d.finished().empty_options.is_empty(),
            "a touched option is not kept empty"
        );
        let stored = serde_json::to_value(&saved).unwrap();
        assert_eq!(stored["empty_options"], json!(["interfaceName"]));
        let plain = serde_json::to_value(proxy(json!({"name": "b"}))).unwrap();
        assert!(plain.get("empty_options").is_none());
    }

    #[test]
    fn a_filled_form_keeps_the_shown_options_that_stay_empty() {
        let mut d = Draft::open(proxy(json!({"name": "a", "type": "vmess"})), false);
        d.add_option(field("interfaceName").unwrap());
        d.fill(
            json!({"name": "b", "type": "vmess", "tls": true})
                .as_object()
                .unwrap()
                .clone(),
        );
        assert_eq!(d.proxy.id, "1");
        assert_eq!(d.proxy.empty_options, ["interfaceName"]);
        assert!(d.shown.contains(&"tls") && d.shown.contains(&"interfaceName"));
    }

    #[test]
    fn easytier_fields_read_their_own_keys() {
        let p = proxy(
            json!({"name": "e", "type": "easytier", "network-name": "home",
            "peers": ["tcp://a:11010", "udp://b:11010"]}),
        );
        let shown = |n: &str| shown_value(&p, field(n).unwrap(), false);
        assert_eq!(shown("networkName"), "home");
        assert_eq!(shown("virtualIpv4"), "DHCP");
        assert_eq!(shown("hostname"), "可选");
        assert_eq!(p.strings_of(field("peers").unwrap().path).len(), 2);
        assert!(p.options().iter().all(|f| !EASYTIER.contains(f)));
    }

    #[test]
    fn the_table_names_each_field_once() {
        let mut seen = HashSet::new();
        assert!(FIELDS.iter().all(|f| seen.insert(f.name)));
        assert_eq!(FIELDS.len(), 252);
        assert_eq!(TYPES.len(), 28);
        assert_eq!(section_of(field_ref("wsHost")), Section::Transport);
        assert_eq!(section_of(field_ref("privateKey")), Section::Authentication);
        assert_eq!(section_of(field_ref("alpn")), Section::Tls);
        assert_eq!(section_of(field_ref("tfo")), Section::Connection);
        assert_eq!(section_of(field_ref("plugin")), Section::Other);
        assert_eq!(section_of(field_ref("xhttpReuse")), Section::Transport);
        assert_eq!(section_of(field_ref("echConfig")), Section::Tls);
        assert_eq!(section_of(field_ref("smuxProtocol")), Section::Connection);
        assert_eq!(section_of(field_ref("tlsCrypt")), Section::Authentication);
        assert!(field_ref("grpcUserAgent").on_demand && !field_ref("realmToken").on_demand);
    }

    #[test]
    fn extra_options_wait_to_be_added() {
        let mut d = Draft::open(proxy(json!({"name": "a", "type": "vless"})), false);
        d.add_option(field_ref("network"));
        d.set_option(field_ref("network"), Some("grpc".into()));
        assert!(d.shown.contains(&"grpcServiceName"));
        assert!(!d.shown.contains(&"grpcUserAgent"));
        let agent = (Section::Transport, field_ref("grpcUserAgent"));
        assert!(d.addable().contains(&agent));
        let mut h = Draft::open(proxy(json!({"name": "h", "type": "hysteria2"})), false);
        h.add_option(field_ref("realm"));
        assert!(h.shown.contains(&"realmServerUrl") && !h.shown.contains(&"realmSni"));
    }

    #[test]
    fn a_plugin_takes_a_mode_it_reads() {
        let ss = proxy(json!({"name": "s", "type": "ss"}));
        let obfs = ss.with_field(field_ref("plugin"), Some("obfs".into()));
        assert_eq!(obfs.definition["plugin-opts"]["mode"], "http");
        let kcp = obfs.with_field(field_ref("plugin"), Some("kcptun".into()));
        assert_eq!(kcp.definition["plugin-opts"]["mode"], "fast");
        let gost = ss.with_field(field_ref("plugin"), Some("gost-plugin".into()));
        assert_eq!(gost.definition["plugin-opts"]["mode"], "websocket");
        assert!(!names(&gost.options()).contains(&"pluginEch"));
        let tls = gost.with_field(field_ref("pluginTls"), Some(true.into()));
        assert!(names(&tls.options()).contains(&"pluginEch"));
        let v2 = ss.with_field(field_ref("plugin"), Some("v2ray-plugin".into()));
        assert!(names(&v2.options()).contains(&"pluginHttpUpgrade"));
        let jls = ss.with_field(field_ref("plugin"), Some("jls".into()));
        assert!(jls.definition.get("plugin-opts").is_none());
        assert!(names(&jls.options()).contains(&"pluginAlpn"));
    }

    #[test]
    fn a_shared_key_is_judged_by_the_field_that_reads_it() {
        let v = proxy(json!({"name": "a", "type": "vless", "network": "h2"}));
        assert_eq!(v.with_type("vmess").definition["network"], "h2");
        let m = proxy(json!({"name": "m", "type": "masque", "network": "h2"}));
        assert!(m.with_type("vless").definition.get("network").is_none());
        let s = proxy(json!({"name": "s", "type": "ssh", "private-key": "k"}));
        assert!(names(&s.options()).contains(&"sshPrivateKey"));
        assert!(!names(&s.options()).contains(&"privateKey"));
        let tuic = proxy(json!({"type": "tuic", "ip": "192.0.2.1"}));
        assert!(tuic.with_type("wireguard").definition.get("ip").is_none());
        let vless = proxy(json!({"type": "vless", "ip": "10.0.0.2"}));
        assert_eq!(vless.with_type("wireguard").definition["ip"], "10.0.0.2");
    }

    #[test]
    fn handshake_only_is_a_masque_switch() {
        let m = proxy(json!({"name": "m", "type": "masque"}));
        assert!(names(&m.options()).contains(&"handshakeOnly"));
        let on = m.with_field(field_ref("handshakeOnly"), Some(true.into()));
        assert_eq!(on.definition["handshake-only"], true);
        let wg = on.with_type("wireguard");
        assert!(!names(&wg.options()).contains(&"handshakeOnly"));
        assert!(wg.definition.get("handshake-only").is_none());
    }

    #[test]
    fn openvpn_and_naive_read_their_own_keys() {
        let o = proxy(json!({"name": "o", "type": "openvpn"}));
        assert_eq!(names(&o.fields()), ["ca", "username", "password"]);
        assert!(o.is_required("ca"));
        assert_eq!(shown_value(&o, field_ref("ca"), false), "必填");
        let o = o.with_field(field_ref("ca"), pem_value("-----BEGIN-----\nx\n"));
        assert_eq!(shown_value(&o, field_ref("ca"), false), "已设置");
        assert_eq!(pem_value("  /etc/ca.pem \n"), Some("/etc/ca.pem".into()));
        assert_eq!(pem_value(" \n "), None);
        assert_eq!(o.choices(field_ref("cipher"))[0], "AES-128-GCM");
        assert!(names(&o.options()).contains(&"tlsCrypt"));
        let n = proxy(json!({"name": "n", "type": "naive"}));
        assert!(n.is_required("server") && names(&n.options()).contains(&"quic"));
        assert!(!names(&n.options()).contains(&"quicCongestionControl"));
        let q = n.with_field(field_ref("quic"), Some(true.into()));
        assert!(names(&q.options()).contains(&"quicCongestionControl"));
    }

    #[test]
    fn fields_and_required_keys_follow_the_type() {
        let p = proxy(json!({"name": "a", "type": "ss"}));
        assert_eq!(names(&p.fields()), ["cipher", "password"]);
        assert!(p.is_required("cipher"));
        assert!(!p.is_required("udp"));
        assert_eq!(p.choices(field_ref("cipher"))[0], "aes-128-gcm");
        let v = proxy(json!({"type": "vmess"}));
        assert_eq!(names(&v.fields()), ["cipher", "alterId", "uuid"]);
        assert_eq!(v.choices(field_ref("cipher"))[0], "auto");
        assert!(proxy(json!({"type": "direct"})).fields().is_empty());
    }

    #[test]
    fn options_open_with_the_values_they_hang_on() {
        let p = proxy(json!({"type": "vless"}));
        let opts = names(&p.options());
        assert!(opts.contains(&"network") && opts.contains(&"flow") && opts.contains(&"tls"));
        assert!(!opts.contains(&"wsPath"));
        let ws = p.with_field(field_ref("network"), Some("ws".into()));
        assert!(names(&ws.options()).contains(&"wsPath"));
        assert!(!names(&ws.options()).contains(&"wsHttpUpgradeFastOpen"));
        let up = ws.with_field(field_ref("wsHttpUpgrade"), Some(true.into()));
        assert!(names(&up.options()).contains(&"wsHttpUpgradeFastOpen"));
        let ss = proxy(json!({"type": "ss", "plugin": "obfs"}));
        let opts = names(&ss.options());
        assert!(opts.contains(&"pluginMode") && !opts.contains(&"pluginPath"));
        assert!(!names(&proxy(json!({"type": "dns"})).options()).contains(&"tfo"));
    }

    #[test]
    fn nested_values_drop_the_maps_they_empty() {
        let p = proxy(json!({"type": "vmess", "network": "ws"}));
        let host = field_ref("wsHost");
        let p = p.with_field(host, Some("h.example".into()));
        assert_eq!(p.definition["ws-opts"]["headers"]["Host"], "h.example");
        assert_eq!(p.value_of(host).unwrap(), "h.example");
        let p = p.with_field(host, Some("".into()));
        assert!(p.definition.get("ws-opts").is_none());
        let p = proxy(json!({"ws-opts": {"headers": {"host": "x"}}}));
        assert_eq!(p.value_of(host).unwrap(), "x");
        let p = p.with_value_at(host.path, Some("y".into()));
        assert_eq!(p.definition["ws-opts"]["headers"], json!({"host": "y"}));
    }

    #[test]
    fn leaving_a_network_drops_its_options() {
        let p = proxy(json!({"type": "vmess", "network": "ws", "ws-opts": {"path": "/a"}}));
        let p = p.with_field(field_ref("network"), Some("grpc".into()));
        assert!(p.definition.get("ws-opts").is_none());
        assert_eq!(p.definition["network"], "grpc");
    }

    #[test]
    fn a_new_type_keeps_what_it_reads_alike() {
        let p = proxy(json!({"name": "a", "type": "ss", "cipher": "aes-128-gcm",
            "password": "pw", "plugin": "obfs", "tfo": true}));
        let v = p.with_type("vmess");
        assert_eq!(v.definition["cipher"], "aes-128-gcm");
        assert_eq!(v.definition["alterId"], 0);
        assert!(v.definition.get("password").is_none());
        assert!(v.definition.get("plugin").is_none());
        assert_eq!(v.definition["tfo"], true);
        let t = p.with_type("trojan");
        assert_eq!(t.definition["password"], "pw");
        assert!(t.definition.get("cipher").is_none());
        let m = p.with_type("mieru");
        assert_eq!(m.definition["transport"], "TCP");
    }

    #[test]
    fn maps_and_lists_read_and_write_as_shown() {
        let p = proxy(json!({"type": "vmess", "network": "http",
            "http-opts": {"headers": {"Host": ["a"], "X": ["1", "2"]}}}));
        let headers = field_ref("httpHeaders");
        assert_eq!(p.string_map_of(headers), [("X".into(), "1, 2".into())]);
        let q = p.with_entries(
            headers,
            &[("X".into(), "1, 2".into()), ("Y".into(), "3".into())],
        );
        let h = &q.definition["http-opts"]["headers"];
        assert_eq!(h["X"], json!(["1", "2"]));
        assert_eq!(h["Y"], json!(["3"]));
        assert_eq!(h["Host"], json!(["a"]));
        assert_eq!(q.strings_of(field_ref("httpHost").path), ["a"]);
        assert_eq!(parse_list("a, b\n\nc"), ["a", "b", "c"]);
        assert_eq!(
            parse_map("Host: x.example\nX: 1:2\n").unwrap(),
            [
                ("Host".into(), "x.example".into()),
                ("X".into(), "1:2".into())
            ]
        );
        assert!(parse_map(": v").is_err());
        assert_eq!(map_text(&[("a".into(), "b".into())]), "a: b");
    }

    #[test]
    fn names_must_be_set_free_and_unique() {
        let a = proxy(json!({"name": "a"}));
        let mut b = proxy(json!({"name": "a"}));
        b.id = "2".into();
        let none = BTreeSet::new();
        assert_eq!(
            issues(&a, &[a.clone(), b.clone()], &none, None),
            [Issue::DuplicateName("a".into())]
        );
        assert!(issues(&a, &[a.clone()], &none, None).is_empty());
        let g = proxy(json!({"name": "GLOBAL"}));
        assert_eq!(
            issues(&g, &[], &none, None),
            [Issue::ReservedName("GLOBAL".into())]
        );
        let e = proxy(json!({}));
        let all = issues(&e, &[], &none, Some("bad"));
        assert_eq!(all, [Issue::EmptyName, Issue::CoreRejected("bad".into())]);
        assert_eq!(
            issues_message(&all),
            "• 名称为空\n• 内核无法解析该代理：bad"
        );
        assert_eq!(issues_message(&all[..1]), "名称为空");
    }

    #[test]
    fn imports_take_free_names() {
        let existing = [proxy(json!({"name": "hk"}))];
        let mut n = 0;
        let got = imported(
            &[
                json!({"name": "hk", "type": "ss"}),
                json!({"server": "s.example", "type": "ss"}),
                json!({"name": "DIRECT", "type": "ss"}),
            ],
            &existing,
            &BTreeSet::new(),
            || {
                n += 1;
                n.to_string()
            },
        );
        let names: Vec<_> = got.iter().map(CustomProxy::name).collect();
        assert_eq!(names, ["hk-01", "s.example", "DIRECT-01"]);
        assert_eq!(got[2].id, "3");
    }

    #[test]
    fn the_draft_lists_added_options_until_removed() {
        let mut d = Draft::open(
            proxy(json!({"name": "a", "type": "vless", "tls": true})),
            false,
        );
        assert_eq!(d.shown, ["tls"]);
        d.add_option(field_ref("network"));
        assert_eq!(d.proxy.definition["network"], "tcp");
        d.set_option(field_ref("network"), Some("ws".into()));
        d.add_option(field_ref("wsPath"));
        assert!(d.listed().iter().any(|f| f.name == "wsPath"));
        assert!(d.addable().iter().all(|(_, f)| f.name != "wsPath"));
        d.remove_option(field_ref("network"));
        assert!(d.proxy.definition.get("network").is_none());
        assert!(!d.shown.contains(&"wsPath"));
        d.set_type("ss");
        assert!(d.shown.is_empty());
        let mut n = Draft::open(proxy(json!({"type": "ss"})), true);
        n.core_error = Some("x".into());
        assert!(n.issues(&[], &BTreeSet::new()).is_empty());
        n.submitted = true;
        assert_eq!(n.issues(&[], &BTreeSet::new()).len(), 2);
    }

    #[test]
    fn rows_show_values_masks_and_hints() {
        let p = proxy(json!({"type": "ss", "password": "secret", "alpn": ["h2"]}));
        assert_eq!(shown_value(&p, field_ref("password"), false), "••••••");
        assert_eq!(shown_value(&p, field_ref("password"), true), "secret");
        assert_eq!(shown_value(&p, field_ref("cipher"), false), "必填");
        assert_eq!(shown_value(&p, field_ref("up"), false), "100 Mbps");
        assert_eq!(shown_value(&p, field_ref("alpn"), false), "1 项");
        assert_eq!(shown_value(&p, field_ref("dns"), false), "无");
        assert_eq!(search(&[p.clone()], "SS").len(), 1);
        assert_eq!(search(&[p], "vmess").len(), 0);
    }

    #[test]
    fn a_pem_given_a_value_is_no_longer_kept_empty() {
        let mut d = Draft::open(proxy(json!({"name": "a", "type": "trojan"})), false);
        let cert = field_ref("certificate");
        d.add_option(cert);
        assert!(d.untouched.contains("certificate"));
        d.proxy = d.proxy.with_field(cert, pem_value("-----BEGIN-----\nx\n"));
        d.settle();
        assert!(!d.untouched.contains("certificate"));
        d.proxy = d.proxy.with_field(cert, pem_value(""));
        d.settle();
        assert!(d.finished().empty_options.is_empty());
    }

    #[test]
    fn numbers_take_digits_alone() {
        assert_eq!(number_value(" 42 "), Some(42));
        assert_eq!(number_value("9999999999"), Some(9_999_999_999));
        assert_eq!(number_value("10000000000"), None);
        assert_eq!(number_value("-1"), None);
        assert_eq!(number_value("+1"), None);
        assert_eq!(number_value("1.5"), None);
        assert_eq!(number_value(""), None);
    }

    /// FlClash's `ProxyField.values` (lib/enum/enum.dart, v0.9.6-pre.3): the name, the kind with
    /// `+` for `extra`, then the key path.
    const FLCLASH_FIELDS: &str = "\
username text username
password secret password
uuid text uuid
psk secret psk
key secret key
privateKey secret private-key
sshPrivateKey privateKey private-key
publicKey text public-key
ca certificate ca
openVpnCert certificate+ cert
openVpnKey privateKey+ key
tlsAuth privateKey+ tls-auth
tlsCrypt privateKey+ tls-crypt
tlsCryptV2 privateKey+ tls-crypt-v2
privateKeyPassphrase secret private-key-passphrase
preSharedKey secret pre-shared-key
authStr secret auth-str
token secret+ token
hysteriaAuth secret+ auth
userkey secret+ userkey
cipher choice cipher
alterId number alterId
openVpnProto choice+ proto
openVpnAuth choice+ auth
protocol choice protocol
obfs choice obfs
transport choice transport
up text up
down text down
upSpeed number+ up-speed
downSpeed number+ down-speed
network choice network
flow choice flow
encryption text+ encryption
packetEncoding choice+ packet-encoding
xudp toggle+ xudp
packetAddr toggle+ packet-addr
globalPadding toggle+ global-padding
authenticatedLength toggle+ authenticated-length
wsPath text ws-opts path
wsHost text ws-opts headers Host
wsHeaders map ws-opts headers
wsMaxEarlyData number ws-opts max-early-data
wsEarlyDataHeaderName text ws-opts early-data-header-name
wsHttpUpgrade toggle ws-opts v2ray-http-upgrade
wsHttpUpgradeFastOpen toggle ws-opts v2ray-http-upgrade-fast-open
httpMethod text http-opts method
httpPath list http-opts path
httpHost list http-opts headers Host
httpHeaders map http-opts headers
h2Host list h2-opts host
h2Path text h2-opts path
grpcServiceName text grpc-opts grpc-service-name
grpcUserAgent text+ grpc-opts grpc-user-agent
grpcPingInterval number+ grpc-opts ping-interval
grpcMaxConnections number+ grpc-opts max-connections
grpcMinStreams number+ grpc-opts min-streams
grpcMaxStreams number+ grpc-opts max-streams
xhttpPath text xhttp-opts path
xhttpHost text xhttp-opts host
xhttpMode choice+ xhttp-opts mode
xhttpHeaders map+ xhttp-opts headers
xhttpNoGrpcHeader toggle+ xhttp-opts no-grpc-header
xhttpPaddingBytes text+ xhttp-opts x-padding-bytes
xhttpPaddingObfsMode toggle+ xhttp-opts x-padding-obfs-mode
xhttpPaddingKey text+ xhttp-opts x-padding-key
xhttpPaddingHeader text+ xhttp-opts x-padding-header
xhttpPaddingPlacement text+ xhttp-opts x-padding-placement
xhttpPaddingMethod text+ xhttp-opts x-padding-method
xhttpUplinkMethod text+ xhttp-opts uplink-http-method
xhttpSessionPlacement text+ xhttp-opts session-placement
xhttpSessionKey text+ xhttp-opts session-key
xhttpSessionTable text+ xhttp-opts session-table
xhttpSessionLength text+ xhttp-opts session-length
xhttpSeqPlacement text+ xhttp-opts seq-placement
xhttpSeqKey text+ xhttp-opts seq-key
xhttpUplinkDataPlacement text+ xhttp-opts uplink-data-placement
xhttpUplinkDataKey text+ xhttp-opts uplink-data-key
xhttpUplinkChunkSize text+ xhttp-opts uplink-chunk-size
xhttpMaxPostBytes text+ xhttp-opts sc-max-each-post-bytes
xhttpMinPostsInterval text+ xhttp-opts sc-min-posts-interval-ms
xhttpReuse map+ xhttp-opts reuse-settings
mkcpSeed secret mkcp-opts seed
mkcpHeader choice mkcp-opts header
mekyaUrl text mekya-opts url
masqueNetwork choice+ network
masqueUri text+ uri
headers map headers
tls toggle tls
sni text sni
servername text servername
alpn list alpn
skipCertVerify toggle skip-cert-verify
disableSni toggle+ disable-sni
fingerprint text+ fingerprint
certificate certificate+ certificate
clientPrivateKey privateKey+ private-key
nameCertVerify text+ name-cert-verify
clientFingerprint choice client-fingerprint
realityPublicKey text reality-opts public-key
realityShortId text reality-opts short-id
realityMlkem toggle+ reality-opts support-x25519mlkem768
ech toggle+ ech-opts enable
echConfig text+ ech-opts config
echQueryServerName text+ ech-opts query-server-name
shadowTlsPassword secret+ shadow-tls-opts password
shadowTlsVersion number+ shadow-tls-opts version
jlsUsername text+ jls-opts username
jlsPassword secret+ jls-opts password
plugin choice plugin
pluginMode choice plugin-opts mode
pluginHost text plugin-opts host
pluginPath text plugin-opts path
pluginUsername text plugin-opts username
pluginPassword secret plugin-opts password
pluginVersion number plugin-opts version
pluginVersionHint choice plugin-opts version-hint
pluginRestlsScript text plugin-opts restls-script
pluginKey secret plugin-opts key
pluginCrypt choice plugin-opts crypt
pluginTls toggle plugin-opts tls
pluginMux toggle plugin-opts mux
pluginSkipCertVerify toggle plugin-opts skip-cert-verify
pluginFingerprint text+ plugin-opts fingerprint
pluginCertificate certificate+ plugin-opts certificate
pluginPrivateKey privateKey+ plugin-opts private-key
pluginNameCertVerify text+ plugin-opts name-cert-verify
pluginAlpn list+ plugin-opts alpn
pluginHeaders map+ plugin-opts headers
pluginHttpUpgrade toggle+ plugin-opts v2ray-http-upgrade
pluginHttpUpgradeFastOpen toggle+ plugin-opts v2ray-http-upgrade-fast-open
pluginEch toggle+ plugin-opts ech-opts enable
pluginEchConfig text+ plugin-opts ech-opts config
pluginEchQueryServerName text+ plugin-opts ech-opts query-server-name
udpOverTcp toggle udp-over-tcp
udpOverTcpVersion number+ udp-over-tcp-version
trojanSs toggle+ ss-opts enabled
trojanSsMethod choice ss-opts method
trojanSsPassword secret ss-opts password
protocolParam text protocol-param
obfsParam text obfs-param
obfsPassword secret obfs-password
obfsSecret secret obfs
obfsMode choice obfs-opts mode
obfsHost text obfs-opts host
obfsOptsUsername text obfs-opts username
obfsOptsPassword secret obfs-opts password
obfsOptsVersion number obfs-opts version
obfsOptsAlpn list+ obfs-opts alpn
obfsOptsFingerprint text+ obfs-opts fingerprint
obfsOptsCertificate certificate+ obfs-opts certificate
obfsOptsPrivateKey privateKey+ obfs-opts private-key
obfsOptsNameCertVerify text+ obfs-opts name-cert-verify
obfsOptsSkipCertVerify toggle+ obfs-opts skip-cert-verify
version number version
reuse toggle+ reuse
snellMode choice+ mode
obfsMinPacketSize number+ obfs-min-packet-size
obfsMaxPacketSize number+ obfs-max-packet-size
ports text ports
hopInterval text hop-interval
obfsProtocol text+ obfs-protocol
congestionController choice congestion-controller
udpRelayMode choice udp-relay-mode
cwnd number+ cwnd
bbrProfile choice+ bbr-profile
udpOverStream toggle+ udp-over-stream
udpOverStreamVersion number+ udp-over-stream-version
fastOpen toggle+ fast-open
serverIp text+ ip
heartbeatInterval number+ heartbeat-interval
requestTimeout number+ request-timeout
handshakeTimeout number+ handshake-timeout
handshakeOnly toggle+ handshake-only
keepAliveInterval number+ keep-alive-interval
quicVersions list+ quic-versions
maxUdpRelayPacketSize number+ max-udp-relay-packet-size
maxOpenStreams number+ max-open-streams
maxDatagramFrameSize number+ max-datagram-frame-size
recvWindowConn number+ recv-window-conn
recvWindow number+ recv-window
initialStreamWindow number+ initial-stream-receive-window
maxStreamWindow number+ max-stream-receive-window
quic toggle quic
quicCongestionControl choice quic-congestion-control
quicSessionReceiveWindow number+ quic-session-receive-window
streamReceiveWindow number+ stream-receive-window
insecureConcurrency number+ insecure-concurrency
initialConnectionWindow number+ initial-connection-receive-window
maxConnectionWindow number+ max-connection-receive-window
disableMtuDiscovery toggle+ disable-mtu-discovery
udpMtu number+ udp-mtu
realm toggle+ realm-opts enable
realmServerUrl text realm-opts server-url
realmToken secret realm-opts token
realmId text realm-opts realm-id
realmStunServers list+ realm-opts stun-servers
realmSni text+ realm-opts sni
realmAlpn list+ realm-opts alpn
realmSkipCertVerify toggle+ realm-opts skip-cert-verify
realmFingerprint text+ realm-opts fingerprint
realmCertificate certificate+ realm-opts certificate
realmPrivateKey privateKey+ realm-opts private-key
realmNameCertVerify text+ realm-opts name-cert-verify
idleSessionCheckInterval number+ idle-session-check-interval
idleSessionTimeout number+ idle-session-timeout
minIdleSession number+ min-idle-session
clientMetadata text+ client-metadata
disableReuse toggle+ disable-reuse
portRange text+ port-range
multiplexing choice+ multiplexing
handshakeMode choice+ handshake-mode
trafficPattern text+ traffic-pattern
hostKey list+ host-key
hostKeyAlgorithms list+ host-key-algorithms
gostForward toggle+ forward
gostMux toggle+ mux
targetRematchName text+ target-rematch-name
targetSubRule text+ target-sub-rule
ip text ip
ipv6 text ipv6
dns list dns
remoteDnsResolve toggle remote-dns-resolve
mtu number mtu
persistentKeepalive number+ persistent-keepalive
refreshServerIpInterval number+ refresh-server-ip-interval
ipStackCongestion choice+ ip-stack congestion-controller
amneziaWg map+ amnezia-wg-option
keyDirection choice+ key-direction
compLzo choice+ comp-lzo
dataCiphers list+ data-ciphers
dataCiphersFallback choice+ data-ciphers-fallback
ping number+ ping
pingRestart number+ ping-restart
tranWindow number+ tran-window
peerInfo map+ peer-info
tfo toggle tfo
mptcp toggle mptcp
interfaceName text interface-name
routingMark number routing-mark
ipVersion choice ip-version
smux toggle+ smux enabled
smuxProtocol choice+ smux protocol
smuxMaxConnections number+ smux max-connections
smuxMinStreams number+ smux min-streams
smuxMaxStreams number+ smux max-streams
smuxPadding toggle+ smux padding
smuxOnlyTcp toggle+ smux only-tcp
smuxStatistic toggle+ smux statistic
smuxBrutal toggle+ smux brutal-opts enabled
smuxBrutalUp text smux brutal-opts up
smuxBrutalDown text smux brutal-opts down
";

    #[test]
    fn the_table_is_flclash_proxy_field() {
        let kind = |k: &str| match k {
            "text" => Kind::Text,
            "secret" => Kind::Secret,
            "number" => Kind::Number,
            "toggle" => Kind::Toggle,
            "choice" => Kind::Choice,
            "list" => Kind::List,
            "map" => Kind::Map,
            "certificate" => Kind::Certificate,
            "privateKey" => Kind::PrivateKey,
            other => panic!("unknown kind {other}"),
        };
        let rows: Vec<&str> = FLCLASH_FIELDS.lines().collect();
        assert_eq!(rows.len(), FIELDS.len());
        for (row, f) in rows.iter().zip(FIELDS) {
            let mut words = row.split(' ');
            let (name, k) = (words.next().unwrap(), words.next().unwrap());
            let path: Vec<&str> = words.collect();
            let want = (name, path, kind(k.trim_end_matches('+')), k.ends_with('+'));
            assert_eq!((f.name, f.path.to_vec(), f.kind, f.on_demand), want);
        }
    }

    #[test]
    fn a_key_two_types_name_differently_follows_the_type_that_wrote_it() {
        let of = |v: Value, kind: &str| proxy(v).with_type(kind).definition;
        let sign_in = proxy(json!({"type": "ssh", "private-key": "pem"}));
        assert!(names(&sign_in.options()).contains(&"sshPrivateKey"));
        assert_eq!(
            sign_in.with_type("trojan").definition,
            json!({"type": "trojan"})
        );
        let client_auth = json!({"type": "trojan", "private-key": "pem"});
        assert_eq!(of(client_auth.clone(), "vless")["private-key"], "pem");
        assert_eq!(of(client_auth, "wireguard"), json!({"type": "wireguard"}));
        let vless = json!({"type": "vless", "reserved": [162, 162, 5]});
        assert_eq!(of(vless, "wireguard")["reserved"], json!([162, 162, 5]));
        assert_eq!(
            of(json!({"type": "vless", "network": "ws"}), "vmess"),
            json!({"type": "vmess", "network": "ws", "cipher": "auto", "alterId": 0})
        );
        assert_eq!(
            of(json!({"type": "wireguard", "ip": "10.0.0.2"}), "masque"),
            json!({"type": "masque", "ip": "10.0.0.2"})
        );
        assert_eq!(
            of(json!({"type": "tuic", "ip": "192.0.2.1"}), "wireguard"),
            json!({"type": "wireguard"})
        );
        assert_eq!(
            of(json!({"type": "hysteria", "auth": "YWJj"}), "openvpn"),
            json!({"type": "openvpn"})
        );
        assert_eq!(
            of(json!({"type": "vless", "ip": "10.0.0.2"}), "wireguard"),
            json!({"type": "wireguard", "ip": "10.0.0.2"})
        );
        assert_eq!(
            of(json!({"type": "ss", "network": "tcp"}), "vmess"),
            json!({"type": "vmess", "network": "tcp", "cipher": "auto", "alterId": 0})
        );
        assert_eq!(
            of(json!({"type": "trojan", "auth": "YWJj"}), "hysteria"),
            json!({"type": "hysteria", "auth": "YWJj"})
        );
    }

    /// The Core's proxy parsers the key check reads (`_parserFunctions`).
    const PARSER_FILES: &[&str] = &[
        "parse",
        "parse/gost_relay",
        "parse/masque",
        "parse/naive",
        "parse/ss",
        "parse/tls",
        "parse/transport",
        "parse/wireguard",
        "openvpn",
        "rematch",
    ];

    const READERS: &[&str] = &[
        "req_string",
        "string",
        "strings",
        "boolean",
        "opt_bool",
        "opt_string",
        "opt_u16",
        "u16",
        "req_u16",
        "u32",
        "u64",
        "i64",
        "loose",
        "string_map",
        "list_map",
        "u8_list",
        "sub",
        "object",
        "mark",
        "has",
        "raw",
    ];

    const HELPERS: &[&str] = &[
        "headers",
        "seconds",
        "reuse_settings",
        "tls_opts",
        "tls_without_reality",
    ];

    const TLS: &[&str] = &["tls_fields", "ech_opts"];

    const COVERS: &[&str] = &["tls_fields", "ech_opts", "shadow_tls_layer", "jls_opts"];

    const V2RAY: &[&str] = &[
        "tls_fields",
        "ech_opts",
        "tls_opts",
        "reality_opts",
        "shadow_tls_layer",
        "jls_opts",
        "network_transport",
        "ws_opts",
        "xhttp_opts",
    ];

    /// `parsers`: the functions that read each type the form makes.
    const PARSERS: &[(&str, &[&str], &[&str])] = &[
        ("ss", &["parse_ss"], &[]),
        ("ssr", &["parse_ssr"], &[]),
        ("socks5", &["parse_socks5", "plain_tls"], &[]),
        ("http", &["parse_http", "plain_tls"], &[]),
        ("vmess", &["parse_vmess", "packet_fields"], V2RAY),
        ("vless", &["parse_vless", "packet_fields"], V2RAY),
        ("trojan", &["parse_trojan"], V2RAY),
        ("anytls", &["parse_anytls"], COVERS),
        ("naive", &["naive"], TLS),
        ("snell", &["parse_snell"], &[]),
        ("hysteria", &["parse_hysteria"], TLS),
        ("hysteria2", &["parse_hysteria2"], TLS),
        ("tuic", &["parse_tuic"], TLS),
        ("wireguard", &["parse_wireguard"], &[]),
        ("shadowquic", &["parse_shadowquic"], &[]),
        ("gost-relay", &["gost_relay_opts"], &[]),
        ("ssh", &["parse_ssh"], &[]),
        ("mieru", &["parse_mieru"], &[]),
        ("masque", &["masque"], &[]),
        ("openvpn", &["openvpn"], &[]),
        ("rematch", &["rematch"], &[]),
        ("direct", &[], &[]),
        ("dns", &[], &[]),
        ("reject", &[], &[]),
    ];

    /// Each function's keys: `[0]` of the node it parses, `[1]` of a map it is handed.
    type Reads = HashMap<String, [HashSet<String>; 2]>;

    fn is_word(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_'
    }

    fn leading(s: &str, pred: impl Fn(char) -> bool) -> &str {
        &s[..s.len() - s.trim_start_matches(pred).len()]
    }

    /// `s` without the word it ends with, and that word.
    fn split_word(s: &str) -> (&str, &str) {
        s.split_at(s.trim_end_matches(is_word).len())
    }

    /// `^(?:pub(?:\(super\))? )?fn (\w+)[\s\S]*?^\}`: each top-level function up to the first
    /// line that starts with `}`.
    fn fns_of(source: &str) -> Vec<(&str, &str)> {
        let mut out = Vec::new();
        let mut open: Option<(usize, &str)> = None;
        let mut at = 0;
        for line in source.split_inclusive('\n') {
            match open {
                Some((start, name)) if line.starts_with('}') => {
                    out.push((name, &source[start..=at]));
                    open = None;
                }
                None => {
                    let rest = ["fn ", "pub fn ", "pub(super) fn "]
                        .into_iter()
                        .find_map(|p| line.strip_prefix(p))
                        .unwrap_or("");
                    let name = leading(rest, is_word);
                    if !name.is_empty() {
                        open = Some((at, name));
                    }
                }
                Some(_) => {}
            }
            at += line.len();
        }
        out
    }

    /// The map a key literal after `before` is read from: `x.reader(`, `helper(&mut x, `,
    /// `port_or_ports(f, port, ` or `non_negative(`.
    fn receiver_of(before: &str) -> Option<&str> {
        for call in ["port_or_ports(f, port, ", "non_negative("] {
            if let Some(head) = before.strip_suffix(call) {
                if !head.ends_with(is_word) {
                    return Some("f");
                }
            }
        }
        let before = before.trim_end();
        if let Some(head) = before.strip_suffix(',') {
            let (head, receiver) = split_word(head);
            let head = head.strip_suffix("&mut ").unwrap_or(head);
            let (_, helper) = split_word(head.strip_suffix('(')?);
            return (!receiver.is_empty() && HELPERS.contains(&helper)).then_some(receiver);
        }
        let (head, method) = split_word(before.strip_suffix('(')?);
        let (_, receiver) = split_word(head.strip_suffix('.')?.trim_end());
        (!receiver.is_empty() && READERS.contains(&method)).then_some(receiver)
    }

    fn reads_of(body: &str) -> Vec<(&str, &str)> {
        let mut out = Vec::new();
        for (at, _) in body.match_indices('"') {
            let rest = &body[at + 1..];
            let key = leading(rest, |c| is_word(c) || c == '-');
            if key.is_empty() || !rest[key.len()..].starts_with('"') {
                continue;
            }
            if let Some(receiver) = receiver_of(&body[..at]) {
                out.push((receiver, key));
            }
        }
        out
    }

    fn parser_functions(root: &Path) -> Reads {
        let mut functions = Reads::new();
        for file in PARSER_FILES {
            let path = root.join(format!("{file}.rs"));
            let source = std::fs::read_to_string(path).unwrap();
            for (name, body) in fns_of(&source) {
                let handed = body.contains("(mut f: Fields<");
                let mut keys: [HashSet<String>; 2] = Default::default();
                for (receiver, key) in reads_of(body) {
                    let of_node = matches!(receiver, "f" | "fields") && !handed;
                    keys[usize::from(!of_node)].insert(key.to_string());
                }
                let name = if name == "parse" {
                    file.rsplit('/').next().unwrap()
                } else {
                    name
                };
                functions.insert(name.to_string(), keys);
            }
        }
        functions
    }

    fn reads(functions: &Reads, names: &[&str], nested: bool) -> HashSet<String> {
        names
            .iter()
            .flat_map(|n| functions[*n][usize::from(nested)].iter().cloned())
            .collect()
    }

    /// The functions that read a nested key (`pluginParsers`, `obfsParsers`, `nested`), else the
    /// type's own.
    fn readers_of(parent: &str, p: &CustomProxy, own: &[&'static str]) -> Vec<&'static str> {
        let value = move |name| p.value_of(field_ref(name)).and_then(Value::as_str);
        let found: Option<&[&str]> = match (parent, value("plugin"), value("obfsMode")) {
            ("plugin-opts", Some("obfs"), _) => Some(&["parse_ss"]),
            ("plugin-opts", Some("v2ray-plugin" | "gost-plugin"), _) => Some(&["websocket_plugin"]),
            ("plugin-opts", Some("shadow-tls"), _) => Some(&["shadow_tls_opts"]),
            ("plugin-opts", Some("jls"), _) => Some(&["jls_plugin"]),
            ("plugin-opts", _, _) => Some(&[]),
            ("obfs-opts", _, Some("http" | "tls")) => Some(&["parse_snell"]),
            ("obfs-opts", _, Some("shadow-tls")) => Some(&["parse_snell", "shadow_tls_opts"]),
            ("obfs-opts", _, Some("jls")) => Some(&["parse_snell", "jls_plugin"]),
            ("ws-opts", _, _) => Some(&["ws_opts"]),
            ("xhttp-opts", _, _) => Some(&["xhttp_opts"]),
            ("http-opts" | "h2-opts" | "grpc-opts", _, _) => Some(&["network_transport"]),
            ("reality-opts", _, _) => Some(&["reality_opts"]),
            ("ech-opts", _, _) => Some(&["ech_opts"]),
            ("shadow-tls-opts", _, _) => Some(&["shadow_tls_layer"]),
            ("jls-opts", _, _) => Some(&["jls_auth"]),
            ("ss-opts", _, _) => Some(&["parse_trojan"]),
            ("realm-opts", _, _) => Some(&["parse_hysteria2"]),
            ("smux" | "brutal-opts", _, _) => Some(&["smux_opts"]),
            _ => None,
        };
        found.unwrap_or(own).to_vec()
    }

    /// FlClash's `every key the form offers is one the core parses for that type`
    /// (test/providers/custom_state_test.dart), against the concord submodule when it is checked
    /// out.
    #[test]
    fn every_key_the_form_offers_is_one_the_core_parses() {
        let concord = Path::new("../concord");
        let root = concord.join("crates/config/src/proxy");
        if !root.is_dir() {
            eprintln!("skipped: {} is not checked out", root.display());
            return;
        }
        let text = std::fs::read_to_string(concord.join("schema/config-schema.json"));
        let schema: Value = serde_json::from_str(&text.unwrap()).unwrap();
        let applied: HashSet<&str> = ["t0", "t1"]
            .into_iter()
            .flat_map(|t| schema["proxy-types"][t].as_array().unwrap())
            .filter_map(Value::as_str)
            .collect();
        let made: HashSet<&str> = PARSERS.iter().map(|(kind, _, _)| *kind).collect();
        let supported: HashSet<&str> = TYPES
            .iter()
            .copied()
            .filter(|t| applied.contains(t))
            .collect();
        assert_eq!(made, supported);

        let functions = parser_functions(&root);
        let selectors = ["network", "plugin", "obfsMode", "obfs"].map(field_ref);
        let unsupported = ["mkcp", "mekya", "restls", "kcptun"];
        let mut checked = HashSet::new();
        for (kind, own, shared) in PARSERS {
            let names = [*own, *shared].concat();
            let mut top_names = names.clone();
            top_names.extend(["common_opts", "smux_opts"]);
            let top = reads(&functions, &top_names, false);
            let mut all = proxy(json!({})).with_value("type", Some((*kind).into()));
            for f in FIELDS.iter().filter(|f| f.kind == Kind::Toggle) {
                all = all.with_value_at(f.path, Some(true.into()));
            }
            let mut variants = vec![all.clone()];
            for selector in selectors {
                for choice in all.choices(selector) {
                    if !unsupported.contains(&choice) {
                        variants.push(all.with_value_at(selector.path, Some(choice.into())));
                    }
                }
            }
            for p in &variants {
                let mut offered = p.fields();
                offered.extend(p.options());
                let paths: HashSet<String> = offered.iter().map(|f| f.path.join(".")).collect();
                assert_eq!(paths.len(), offered.len(), "{kind} offers a key twice");
                for f in &offered {
                    checked.insert(f.name);
                    let path = f.path;
                    assert!(top.contains(&path[0].to_lowercase()), "{kind} {}", f.name);
                    if path.len() == 1 || path[path.len() - 1] == "Host" {
                        continue;
                    }
                    let readers = readers_of(path[path.len() - 2], p, &names);
                    let nested = reads(&functions, &readers, true);
                    assert!(nested.contains(path[path.len() - 1]), "{kind} {}", f.name);
                }
            }
        }
        let unchecked: BTreeSet<&str> = FIELDS
            .iter()
            .map(|f| f.name)
            .filter(|n| !checked.contains(n))
            .collect();
        let expected = BTreeSet::from([
            "key",
            "mkcpSeed",
            "mkcpHeader",
            "mekyaUrl",
            "pluginVersionHint",
            "pluginRestlsScript",
            "pluginKey",
            "pluginCrypt",
        ]);
        assert_eq!(unchecked, expected);
    }
}
