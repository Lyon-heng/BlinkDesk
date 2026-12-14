package tailnet

import (
	"context"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/pion/logging"
	"github.com/pion/turn/v3"
	"tailscale.com/ipn"
	"tailscale.com/tsnet"
)

// StatusSnapshot describes the current embedded Tailscale node state for UI polling.
type StatusSnapshot struct {
	Enabled  bool   `json:"enabled"`
	State    string `json:"state"`
	AuthURL  string `json:"auth_url,omitempty"`
	IP4      string `json:"ip4,omitempty"`
	IP6      string `json:"ip6,omitempty"`
	Hostname string `json:"hostname"`
	WsURL    string `json:"ws_url,omitempty"`
	TurnPort int    `json:"turn_port,omitempty"`
	Error    string `json:"error,omitempty"`
}

// Options configures the embedded Tailscale tsnet node and TURN relay.
type Options struct {
	StateDir         string
	Hostname         string
	WsPort           int
	TurnPort         int
	TurnStaticSecret string
	TurnUsername     string
	TurnPassword     string
	Logger           *slog.Logger
}

// Manager owns the embedded tsnet.Server and its companion pion/turn relay.
type Manager struct {
	opts   Options
	logger *slog.Logger
	server *tsnet.Server

	ctx    context.Context
	cancel context.CancelFunc

	mu          sync.RWMutex
	state       string
	authURL     string
	ip4         string
	ip6         string
	lastErr     string
	turnServer  *turn.Server
	turnStarted bool
	turnHasTS   bool
}

// Start initializes the embedded tsnet node without blocking callers if interactive login is needed.
func Start(opts Options) (*Manager, error) {
	if opts.Logger == nil {
		opts.Logger = slog.Default()
	}
	if opts.WsPort <= 0 {
		opts.WsPort = 8443
	}
	if opts.TurnPort <= 0 {
		opts.TurnPort = 3478
	}
	if strings.TrimSpace(opts.Hostname) == "" {
		if h, err := os.Hostname(); err == nil && strings.TrimSpace(h) != "" {
			opts.Hostname = sanitizeHostname(h)
		} else {
			opts.Hostname = "p2p-remote-pc"
		}
	} else {
		opts.Hostname = sanitizeHostname(opts.Hostname)
	}
	if strings.TrimSpace(opts.StateDir) == "" {
		opts.StateDir = "tailscale-state"
	}
	absDir, err := filepath.Abs(opts.StateDir)
	if err == nil {
		opts.StateDir = absDir
	}
	if err := os.MkdirAll(opts.StateDir, 0o700); err != nil {
		return nil, fmt.Errorf("create tailscale state dir: %w", err)
	}

	ctx, cancel := context.WithCancel(context.Background())
	ts := &tsnet.Server{
		Dir:      opts.StateDir,
		Hostname: opts.Hostname,
		UserLogf: func(format string, args ...any) {
			opts.Logger.Info("tailscale", "msg", fmt.Sprintf(format, args...))
		},
		Logf: func(format string, args ...any) {},
	}

	if err := ts.Start(); err != nil {
		cancel()
		return nil, fmt.Errorf("start tsnet server: %w", err)
	}

	m := &Manager{
		opts:   opts,
		logger: opts.Logger,
		server: ts,
		ctx:    ctx,
		cancel: cancel,
		state:  "Starting",
	}

	// 先绑定主机网卡上的 UDP :3478，中继能力不依赖 Tailscale 是否已登录。
	m.ensureTurnServer("")

	go m.watchIPNBus()
	go func() {
		if _, err := ts.Up(ctx); err != nil && !errors.Is(err, context.Canceled) {
			m.mu.Lock()
			m.lastErr = err.Error()
			m.mu.Unlock()
			m.logger.Warn("tsnet Up exited", "err", err)
		}
	}()

	return m, nil
}

// ListenTCP opens a TCP listener on the Tailscale interface.
func (m *Manager) ListenTCP(addr string) (net.Listener, error) {
	return m.server.Listen("tcp", addr)
}

// Status returns a thread-safe snapshot of the node's state and Tailscale IPs.
func (m *Manager) Status() StatusSnapshot {
	ip4, ip6 := m.server.TailscaleIPs()
	m.mu.RLock()
	st := m.state
	authURL := m.authURL
	cachedIP4 := m.ip4
	cachedIP6 := m.ip6
	lastErr := m.lastErr
	m.mu.RUnlock()

	ip4Str := cachedIP4
	if ip4.IsValid() {
		ip4Str = ip4.String()
	}
	ip6Str := cachedIP6
	if ip6.IsValid() {
		ip6Str = ip6.String()
	}

	wsURL := ""
	if ip4Str != "" {
		wsURL = fmt.Sprintf("ws://%s:%d/ws", ip4Str, m.opts.WsPort)
	} else if ip6Str != "" {
		wsURL = fmt.Sprintf("ws://[%s]:%d/ws", ip6Str, m.opts.WsPort)
	}

	return StatusSnapshot{
		Enabled:  true,
		State:    st,
		AuthURL:  authURL,
		IP4:      ip4Str,
		IP6:      ip6Str,
		Hostname: m.opts.Hostname,
		WsURL:    wsURL,
		TurnPort: m.opts.TurnPort,
		Error:    lastErr,
	}
}

// TriggerLogin starts an interactive Tailscale browser login and returns the updated snapshot.
func (m *Manager) TriggerLogin(ctx context.Context) (StatusSnapshot, error) {
	lc, err := m.server.LocalClient()
	if err != nil {
		return m.Status(), err
	}
	if err := lc.StartLoginInteractive(ctx); err != nil {
		return m.Status(), err
	}
	deadline := time.Now().Add(8 * time.Second)
	for time.Now().Before(deadline) {
		snap := m.Status()
		if snap.AuthURL != "" || snap.State == "Running" {
			return snap, nil
		}
		select {
		case <-ctx.Done():
			return m.Status(), ctx.Err()
		case <-time.After(150 * time.Millisecond):
		}
	}
	return m.Status(), nil
}

// Logout disconnects the node from Tailscale and clears its session key.
func (m *Manager) Logout(ctx context.Context) error {
	lc, err := m.server.LocalClient()
	if err != nil {
		return err
	}
	if err := lc.Logout(ctx); err != nil {
		return err
	}
	m.mu.Lock()
	m.ip4 = ""
	m.ip6 = ""
	m.authURL = ""
	m.state = "NeedsLogin"
	if m.turnServer != nil {
		_ = m.turnServer.Close()
		m.turnServer = nil
		m.turnStarted = false
	}
	m.mu.Unlock()
	return nil
}

// Close shuts down the embedded TURN server and tsnet node.
func (m *Manager) Close() error {
	m.cancel()
	m.mu.Lock()
	if m.turnServer != nil {
		_ = m.turnServer.Close()
		m.turnServer = nil
		m.turnStarted = false
	}
	m.mu.Unlock()
	return m.server.Close()
}

func (m *Manager) watchIPNBus() {
	for m.ctx.Err() == nil {
		lc, err := m.server.LocalClient()
		if err != nil {
			time.Sleep(300 * time.Millisecond)
			continue
		}
		watcher, err := lc.WatchIPNBus(m.ctx, ipn.NotifyInitialState)
		if err != nil {
			time.Sleep(500 * time.Millisecond)
			continue
		}
		for m.ctx.Err() == nil {
			n, err := watcher.Next()
			if err != nil {
				break
			}
			m.applyNotify(n)
		}
		_ = watcher.Close()
	}
}

func (m *Manager) applyNotify(n ipn.Notify) {
	ip4, ip6 := m.server.TailscaleIPs()

	m.mu.Lock()
	if n.State != nil {
		m.state = n.State.String()
		if *n.State == ipn.Running {
			m.authURL = ""
			m.lastErr = ""
		}
	}
	if n.BrowseToURL != nil && *n.BrowseToURL != "" {
		m.authURL = *n.BrowseToURL
	}
	if n.LoginFinished != nil {
		m.authURL = ""
		m.lastErr = ""
	}
	if n.ErrMessage != nil && *n.ErrMessage != "" {
		m.lastErr = *n.ErrMessage
	}
	if ip4.IsValid() {
		m.ip4 = ip4.String()
	}
	if ip6.IsValid() {
		m.ip6 = ip6.String()
	}
	shouldStartTurn := m.ip4 != "" && m.state == ipn.Running.String() && (!m.turnStarted || !m.turnHasTS)
	targetIP4 := m.ip4
	m.mu.Unlock()

	if shouldStartTurn {
		m.ensureTurnServer(targetIP4)
	}
}

func (m *Manager) ensureTurnServer(tsIP4 string) {
	m.mu.Lock()
	needsTs := tsIP4 != "" && !m.turnHasTS
	if m.turnServer != nil && !needsTs {
		m.mu.Unlock()
		return
	}
	if m.turnServer != nil {
		_ = m.turnServer.Close()
		m.turnServer = nil
	}
	if needsTs {
		m.turnHasTS = true
	}
	m.mu.Unlock()

	relayIP := detectOutboundIPv4()
	if relayIP == nil {
		relayIP = net.ParseIP("127.0.0.1")
	}

	relayGen := &turn.RelayAddressGeneratorStatic{
		RelayAddress: relayIP,
		Address:      relayIP.String(),
	}

	var pktConfigs []turn.PacketConnConfig
	// 主机网卡上的 UDP :3478 始终优先启动，不依赖 Tailscale 登录，
	// 这样「公网连接」在纯局域网/端口映射部署下也能拿到中继候选。
	if hostPC, herr := net.ListenPacket("udp4", fmt.Sprintf("0.0.0.0:%d", m.opts.TurnPort)); herr == nil {
		pktConfigs = append(pktConfigs, turn.PacketConnConfig{
			PacketConn:            hostPC,
			RelayAddressGenerator: relayGen,
		})
	} else {
		m.logger.Warn("failed to bind host TURN UDP socket", "err", herr)
	}
	// Tailscale 登录后才有的虚拟网卡地址，供公网组网内的客户端使用。
	if tsIP4 != "" {
		if pc, err := m.server.ListenPacket("udp4", fmt.Sprintf("%s:%d", tsIP4, m.opts.TurnPort)); err == nil {
			pktConfigs = append(pktConfigs, turn.PacketConnConfig{
				PacketConn:            pc,
				RelayAddressGenerator: relayGen,
			})
		} else {
			m.logger.Error("failed to bind Tailscale TURN UDP socket", "err", err)
		}
	}
	if len(pktConfigs) == 0 {
		m.mu.Lock()
		m.lastErr = "no TURN UDP socket could be bound"
		m.mu.Unlock()
		return
	}

	logFactory := logging.NewDefaultLoggerFactory()
	var authHandler turn.AuthHandler
	if m.opts.TurnStaticSecret != "" {
		authHandler = turn.LongTermTURNRESTAuthHandler(
			m.opts.TurnStaticSecret,
			logFactory.NewLogger("turn-auth"),
		)
	} else {
		expectedUser := m.opts.TurnUsername
		expectedKey := turn.GenerateAuthKey(expectedUser, "p2p-remote-pc", m.opts.TurnPassword)
		authHandler = func(username, realm string, srcAddr net.Addr) ([]byte, bool) {
			if subtle.ConstantTimeCompare([]byte(username), []byte(expectedUser)) == 1 {
				return expectedKey, true
			}
			return nil, false
		}
	}

	srv, err := turn.NewServer(turn.ServerConfig{
		Realm:             "p2p-remote-pc",
		AuthHandler:       authHandler,
		PacketConnConfigs: pktConfigs,
		LoggerFactory:     logFactory,
	})
	if err != nil {
		for _, cfg := range pktConfigs {
			_ = cfg.PacketConn.Close()
		}
		m.logger.Error("failed to start embedded TURN server", "err", err)
		m.mu.Lock()
		m.turnStarted = false
		m.lastErr = fmt.Sprintf("start turn server: %v", err)
		m.mu.Unlock()
		return
	}

	m.mu.Lock()
	m.turnServer = srv
	m.turnStarted = true
	m.mu.Unlock()
	m.logger.Info("embedded TURN server started",
		"ts_udp", fmt.Sprintf("%s:%d", tsIP4, m.opts.TurnPort),
		"host_udp", fmt.Sprintf("0.0.0.0:%d", m.opts.TurnPort),
		"relay_ip", relayIP.String(),
	)
}

// HandleStatus serves HTTP GET /tailscale/status (loopback-only).
func (m *Manager) HandleStatus(w http.ResponseWriter, r *http.Request) {
	if !isLoopbackRequest(r) {
		http.Error(w, "forbidden", http.StatusForbidden)
		return
	}
	writeJSON(w, http.StatusOK, m.Status())
}

// HandleLogin serves HTTP POST/GET /tailscale/login (loopback-only).
func (m *Manager) HandleLogin(w http.ResponseWriter, r *http.Request) {
	if !isLoopbackRequest(r) {
		http.Error(w, "forbidden", http.StatusForbidden)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	snap, err := m.TriggerLogin(ctx)
	if err != nil {
		snap.Error = err.Error()
		writeJSON(w, http.StatusInternalServerError, snap)
		return
	}
	writeJSON(w, http.StatusOK, snap)
}

// HandleLogout serves HTTP POST /tailscale/logout (loopback-only).
func (m *Manager) HandleLogout(w http.ResponseWriter, r *http.Request) {
	if !isLoopbackRequest(r) {
		http.Error(w, "forbidden", http.StatusForbidden)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	if err := m.Logout(ctx); err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, m.Status())
}

func isLoopbackRequest(r *http.Request) bool {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	ip := net.ParseIP(strings.Trim(host, "[]"))
	return ip != nil && ip.IsLoopback()
}

func writeJSON(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(v)
}

func detectOutboundIPv4() net.IP {
	conn, err := net.DialTimeout("udp4", "8.8.8.8:80", 500*time.Millisecond)
	if err == nil {
		defer conn.Close()
		if addr, ok := conn.LocalAddr().(*net.UDPAddr); ok && addr.IP != nil && !addr.IP.IsLoopback() {
			if v4 := addr.IP.To4(); v4 != nil {
				return v4
			}
		}
	}
	ifaces, err := net.Interfaces()
	if err != nil {
		return nil
	}
	for _, iface := range ifaces {
		if iface.Flags&net.FlagUp == 0 || iface.Flags&net.FlagLoopback != 0 {
			continue
		}
		addrs, _ := iface.Addrs()
		for _, a := range addrs {
			if ipNet, ok := a.(*net.IPNet); ok {
				if v4 := ipNet.IP.To4(); v4 != nil && !v4.IsLoopback() && !v4.IsLinkLocalUnicast() {
					return v4
				}
			}
		}
	}
	return nil
}

func sanitizeHostname(raw string) string {
	raw = strings.ToLower(strings.TrimSpace(raw))
	var b strings.Builder
	for _, r := range raw {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '-' {
			b.WriteRune(r)
		} else if r == '_' || r == ' ' {
			b.WriteByte('-')
		}
	}
	out := strings.Trim(b.String(), "-")
	if out == "" {
		return "p2p-remote-pc"
	}
	if len(out) > 48 {
		out = out[:48]
	}
	return out
}

// ParseListenPort extracts TCP port from SIGNALING_LISTEN_ADDR (e.g. ":8443").
func ParseListenPort(listenAddr string, fallback int) int {
	_, portStr, err := net.SplitHostPort(listenAddr)
	if err != nil {
		return fallback
	}
	p, err := strconv.Atoi(portStr)
	if err != nil || p <= 0 {
		return fallback
	}
	return p
}
