package config

import (
	"errors"
	"net"
	"os"
	"strconv"
	"strings"
	"time"
)

// Config holds runtime configuration for the Go WebSocket signaling server.
type Config struct {
	ListenAddr        string
	TLSCertFile       string
	TLSKeyFile        string
	AllowInsecureWS   bool
	AllowPublicList   bool
	AllowedOrigins    []string
	TrustedProxies    []*net.IPNet
	HeartbeatInterval time.Duration
	HeartbeatTimeout  time.Duration
	SweepInterval     time.Duration
	SessionTTL        time.Duration
	TurnCredTTL       time.Duration
	MaxAuthPerMin     int
	MaxQueryPerMin    int
	MaxMessageBytes   int64
	MaxMessageSkew    time.Duration
	StunURLs          []string
	TurnURLs          []string
	TurnStaticSecret  string
	TurnUsername      string
	TurnPassword      string
	TailscaleEnable   bool
	TailscaleStateDir string
	TailscaleHostname string
	TailscaleTurnPort int
}

// LoadFromEnv loads configuration from environment variables with hardened defaults.
func LoadFromEnv() (Config, error) {
	cfg := Config{
		ListenAddr:        getEnvOrDefault("SIGNALING_LISTEN_ADDR", ":8443"),
		TLSCertFile:       strings.TrimSpace(os.Getenv("SIGNALING_TLS_CERT")),
		TLSKeyFile:        strings.TrimSpace(os.Getenv("SIGNALING_TLS_KEY")),
		AllowInsecureWS:   getEnvBool("SIGNALING_ALLOW_INSECURE_WS", false),
		AllowPublicList:   getEnvBool("SIGNALING_ALLOW_PUBLIC_LIST", false),
		AllowedOrigins:    splitCSV(os.Getenv("SIGNALING_ALLOWED_ORIGINS")),
		TrustedProxies:    parseCIDRs(splitCSV(os.Getenv("SIGNALING_TRUSTED_PROXIES"))),
		HeartbeatInterval: time.Duration(getEnvInt("SIGNALING_HEARTBEAT_INTERVAL_SEC", 15)) * time.Second,
		HeartbeatTimeout:  time.Duration(getEnvInt("SIGNALING_HEARTBEAT_TIMEOUT_SEC", 45)) * time.Second,
		SweepInterval:     time.Duration(getEnvInt("SIGNALING_SWEEP_INTERVAL_SEC", 5)) * time.Second,
		SessionTTL:        time.Duration(getEnvInt("SIGNALING_SESSION_TTL_SEC", 3600)) * time.Second,
		TurnCredTTL:       time.Duration(getEnvInt("TURN_CREDENTIAL_TTL_SEC", 3600)) * time.Second,
		MaxAuthPerMin:     getEnvInt("SIGNALING_MAX_AUTH_PER_MIN", 20),
		MaxQueryPerMin:    getEnvInt("SIGNALING_MAX_QUERY_PER_MIN", 30),
		MaxMessageBytes:   int64(getEnvInt("SIGNALING_MAX_MSG_BYTES", 256*1024)),
		MaxMessageSkew:    time.Duration(getEnvInt("SIGNALING_MAX_MSG_SKEW_SEC", 300)) * time.Second,
		// 默认只下发国内 STUN；未部署 Coturn 时不再广告不可达的 127.0.0.1 TURN 候选
		StunURLs:          splitCSV(getEnvOrDefault("STUN_URLS", "stun:stun.hitv.com:3478,stun:stun.douyucdn.cn:18000")),
		TurnURLs:          splitCSV(getEnvOrDefault("TURN_URLS", "")),
		TurnStaticSecret:  strings.TrimSpace(os.Getenv("COTURN_STATIC_SECRET")),
		TurnUsername:      strings.TrimSpace(os.Getenv("COTURN_USER")),
		TurnPassword:      strings.TrimSpace(os.Getenv("COTURN_PASS")),
		TailscaleEnable:   getEnvBool("TAILSCALE_ENABLE", false),
		TailscaleStateDir: getEnvOrDefault("TAILSCALE_STATE_DIR", "tailscale-state"),
		TailscaleHostname: strings.TrimSpace(os.Getenv("TAILSCALE_HOSTNAME")),
		TailscaleTurnPort: getEnvInt("TAILSCALE_TURN_PORT", 3478),
	}

	if cfg.TurnStaticSecret == "" && (cfg.TurnUsername == "" || cfg.TurnPassword == "") {
		return Config{}, errors.New("COTURN_STATIC_SECRET (recommended) or COTURN_USER/COTURN_PASS must be set")
	}
	if (cfg.TLSCertFile == "") != (cfg.TLSKeyFile == "") {
		return Config{}, errors.New("SIGNALING_TLS_CERT and SIGNALING_TLS_KEY must both be set or both empty")
	}
	if cfg.TLSCertFile == "" && !cfg.AllowInsecureWS && !IsLoopbackListenAddr(cfg.ListenAddr) {
		return Config{}, errors.New("non-loopback listener requires TLS (set SIGNALING_TLS_CERT/KEY, or set SIGNALING_ALLOW_INSECURE_WS=true explicitly for LAN testing)")
	}
	return cfg, nil
}

// IsLoopbackListenAddr returns true when ListenAddr binds strictly to loopback.
func IsLoopbackListenAddr(addr string) bool {
	host, _, err := net.SplitHostPort(addr)
	if err != nil {
		return false
	}
	h := strings.TrimSpace(strings.Trim(host, "[]"))
	if strings.EqualFold(h, "localhost") {
		return true
	}
	ip := net.ParseIP(h)
	return ip != nil && ip.IsLoopback()
}

func getEnvOrDefault(key, def string) string {
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		return v
	}
	return def
}

func getEnvInt(key string, def int) int {
	v := strings.TrimSpace(os.Getenv(key))
	if v == "" {
		return def
	}
	n, err := strconv.Atoi(v)
	if err != nil || n <= 0 {
		return def
	}
	return n
}

func getEnvBool(key string, def bool) bool {
	v := strings.TrimSpace(strings.ToLower(os.Getenv(key)))
	switch v {
	case "1", "true", "yes", "on":
		return true
	case "0", "false", "no", "off":
		return false
	default:
		return def
	}
}

func splitCSV(raw string) []string {
	if strings.TrimSpace(raw) == "" {
		return nil
	}
	parts := strings.Split(raw, ",")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		if t := strings.TrimSpace(p); t != "" {
			out = append(out, t)
		}
	}
	return out
}

func parseCIDRs(items []string) []*net.IPNet {
	out := make([]*net.IPNet, 0, len(items))
	for _, item := range items {
		if !strings.Contains(item, "/") {
			if ip := net.ParseIP(item); ip != nil {
				bits := 32
				if ip.To4() == nil {
					bits = 128
				}
				out = append(out, &net.IPNet{IP: ip, Mask: net.CIDRMask(bits, bits)})
			}
			continue
		}
		if _, cidr, err := net.ParseCIDR(item); err == nil {
			out = append(out, cidr)
		}
	}
	return out
}
