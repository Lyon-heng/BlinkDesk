package tsbridge

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	_ "tailscale.com/feature/androidbin"
	"tailscale.com/ipn"
	"tailscale.com/net/netmon"
	"tailscale.com/tsnet"
)

type StatusPayload struct {
	Started       bool   `json:"started"`
	State         string `json:"state"`
	AuthURL       string `json:"authUrl"`
	IP4           string `json:"ip4"`
	IP6           string `json:"ip6"`
	Hostname      string `json:"hostname"`
	Error         string `json:"error"`
	TunnelActive  bool   `json:"tunnelActive"`
	TargetHost    string `json:"targetHost"`
	LocalWsPort   int    `json:"localWsPort"`
	LocalTurnPort int    `json:"localTurnPort"`
}

type PeerInfo struct {
	ID       string `json:"id"`
	HostName string `json:"hostName"`
	DNSName  string `json:"dnsName"`
	IP4      string `json:"ip4"`
	OS       string `json:"os"`
	Online   bool   `json:"online"`
}

type TunnelPorts struct {
	WsPort   int `json:"wsPort"`
	TurnPort int `json:"turnPort"`
}

type udpSession struct {
	clientAddr net.Addr
	remoteConn net.Conn
	lastActive time.Time
}

var (
	mu       sync.Mutex
	server   *tsnet.Server
	rootCtx  context.Context
	rootStop context.CancelFunc

	started      bool
	stateDirUsed string
	hostnameUsed string
	curState     = "Stopped"
	curAuthURL   = ""
	curIP4       = ""
	curIP6       = ""
	curErr       = ""

	tunnelMu     sync.Mutex
	tunnelCtx    context.Context
	tunnelStop   context.CancelFunc
	tunnelTarget string
	tunnelWsRem  int
	tunnelTrRem  int
	wsListener   net.Listener
	udpSock      net.PacketConn
	localWsPort  int
	localTrPort  int

	ifMu            sync.RWMutex
	androidIfaces   []netmon.Interface
)

type androidIfaceDTO struct {
	Name  string   `json:"name"`
	Index int      `json:"index"`
	MTU   int      `json:"mtu"`
	Up    bool     `json:"up"`
	CIDRs []string `json:"cidrs"`
}

func init() {
	netmon.RegisterInterfaceGetter(getAndroidInterfaces)
}

// UpdateInterfaces receives active network interfaces collected by Android ConnectivityManager
// so tsnet never invokes netlink RTM_GETLINK/RTM_GETADDR (blocked on Android API 30+).
func UpdateInterfaces(jsonStr string) {
	var dtos []androidIfaceDTO
	if err := json.Unmarshal([]byte(jsonStr), &dtos); err != nil {
		return
	}
	parsed := make([]netmon.Interface, 0, len(dtos)+1)
	for i, d := range dtos {
		if d.Name == "" || len(d.CIDRs) == 0 {
			continue
		}
		idx := d.Index
		if idx <= 0 {
			idx = i + 2
		}
		mtu := d.MTU
		if mtu <= 0 {
			mtu = 1500
		}
		var addrs []net.Addr
		for _, cidr := range d.CIDRs {
			if pfx, err := netip.ParsePrefix(cidr); err == nil {
				bits := 32
				if pfx.Addr().Is6() {
					bits = 128
				}
				addrs = append(addrs, &net.IPNet{
					IP:   pfx.Addr().AsSlice(),
					Mask: net.CIDRMask(pfx.Bits(), bits),
				})
			}
		}
		if len(addrs) == 0 {
			continue
		}
		flags := net.FlagBroadcast | net.FlagMulticast
		if d.Up {
			flags |= net.FlagUp | net.FlagRunning
		}
		parsed = append(parsed, netmon.Interface{
			Interface: &net.Interface{
				Index: idx,
				MTU:   mtu,
				Name:  d.Name,
				Flags: flags,
			},
			AltAddrs: addrs,
		})
	}
	ifMu.Lock()
	androidIfaces = parsed
	ifMu.Unlock()
}

func getAndroidInterfaces() ([]netmon.Interface, error) {
	ifMu.RLock()
	cached := make([]netmon.Interface, len(androidIfaces))
	copy(cached, androidIfaces)
	ifMu.RUnlock()

	if len(cached) > 0 {
		return cached, nil
	}
	return probeSyntheticInterfaces(), nil
}

func probeSyntheticInterfaces() []netmon.Interface {
	var out []netmon.Interface
	var addrs []net.Addr
	seen := map[netip.Addr]bool{}
	for _, target := range []struct {
		net  string
		addr string
		bits int
	}{
		{"udp4", "114.114.114.114:53", 32},
		{"udp4", "8.8.8.8:53", 32},
		{"udp6", "[240c::6666]:53", 128},
		{"udp6", "[2001:4860:4860::8888]:53", 128},
	} {
		if ip, ok := probeOutboundIP(target.net, target.addr); ok && !seen[ip] {
			seen[ip] = true
			addrs = append(addrs, &net.IPNet{
				IP:   ip.AsSlice(),
				Mask: net.CIDRMask(target.bits, target.bits),
			})
		}
	}
	if len(addrs) > 0 {
		out = append(out, netmon.Interface{
			Interface: &net.Interface{
				Index: 2,
				MTU:   1500,
				Name:  "android0",
				Flags: net.FlagUp | net.FlagRunning | net.FlagBroadcast | net.FlagMulticast,
			},
			AltAddrs: addrs,
		})
	}
	out = append(out, netmon.Interface{
		Interface: &net.Interface{
			Index: 1,
			MTU:   65536,
			Name:  "lo",
			Flags: net.FlagUp | net.FlagLoopback | net.FlagRunning,
		},
		AltAddrs: []net.Addr{
			&net.IPNet{IP: net.IPv4(127, 0, 0, 1), Mask: net.CIDRMask(8, 32)},
		},
	})
	return out
}

func probeOutboundIP(network, addr string) (netip.Addr, bool) {
	d := net.Dialer{Timeout: 500 * time.Millisecond}
	c, err := d.Dial(network, addr)
	if err != nil {
		return netip.Addr{}, false
	}
	defer c.Close()
	ua, ok := c.LocalAddr().(*net.UDPAddr)
	if !ok {
		return netip.Addr{}, false
	}
	ip, ok := netip.AddrFromSlice(ua.IP)
	if !ok {
		return netip.Addr{}, false
	}
	ip = ip.Unmap()
	if ip.IsLoopback() || ip.IsUnspecified() {
		return netip.Addr{}, false
	}
	return ip, true
}

// Start initializes and starts the embedded userspace Tailscale node without blocking on login.
func Start(stateDir, hostname, authKey string) error {
	mu.Lock()
	if started && server != nil {
		mu.Unlock()
		return nil
	}
	if strings.TrimSpace(stateDir) == "" {
		mu.Unlock()
		return errors.New("stateDir is required")
	}
	if strings.TrimSpace(hostname) == "" {
		hostname = "android-controller"
	} else {
		hostname = sanitizeHostname(hostname)
	}
	if err := os.MkdirAll(stateDir, 0o700); err != nil {
		mu.Unlock()
		return fmt.Errorf("mkdir stateDir: %w", err)
	}
	// Android app sandboxes lack HOME, XDG_CACHE_HOME, TMPDIR, and /tmp; redirect all Go/Tailscale state & log dirs into stateDir.
	_ = os.Setenv("TS_LOGS_DIR", stateDir)
	_ = os.Setenv("HOME", stateDir)
	_ = os.Setenv("XDG_CACHE_HOME", stateDir)
	_ = os.Setenv("XDG_CONFIG_HOME", stateDir)
	_ = os.Setenv("TMPDIR", stateDir)

	ctx, cancel := context.WithCancel(context.Background())
	ts := &tsnet.Server{
		Dir:      stateDir,
		Hostname: hostname,
		AuthKey:  strings.TrimSpace(authKey),
		Logf:     func(string, ...any) {},
		UserLogf: func(string, ...any) {},
	}

	if err := ts.Start(); err != nil {
		cancel()
		curErr = err.Error()
		mu.Unlock()
		return fmt.Errorf("tsnet start: %w", err)
	}

	server = ts
	rootCtx = ctx
	rootStop = cancel
	started = true
	stateDirUsed = stateDir
	hostnameUsed = hostname
	curState = "Starting"
	curErr = ""
	mu.Unlock()

	go watchIPNBus(ctx, ts)
	go func() {
		if _, err := ts.Up(ctx); err != nil && !errors.Is(err, context.Canceled) {
			mu.Lock()
			curErr = err.Error()
			mu.Unlock()
		}
	}()
	return nil
}

// Stop shuts down active tunnels and closes the embedded Tailscale node.
func Stop() {
	StopTunnel()

	mu.Lock()
	cancel := rootStop
	ts := server
	rootStop = nil
	rootCtx = nil
	server = nil
	started = false
	curState = "Stopped"
	curAuthURL = ""
	curIP4 = ""
	curIP6 = ""
	mu.Unlock()

	if cancel != nil {
		cancel()
	}
	if ts != nil {
		_ = ts.Close()
	}
}

// GetStatus returns a JSON StatusPayload describing current Tailscale and tunnel state.
func GetStatus() string {
	mu.Lock()
	ts := server
	isStarted := started
	st := curState
	authURL := curAuthURL
	ip4Str := curIP4
	ip6Str := curIP6
	hName := hostnameUsed
	errStr := curErr
	mu.Unlock()

	if ts != nil {
		ip4, ip6 := ts.TailscaleIPs()
		if ip4.IsValid() {
			ip4Str = ip4.String()
		}
		if ip6.IsValid() {
			ip6Str = ip6.String()
		}
	}

	tunnelMu.Lock()
	tActive := wsListener != nil && udpSock != nil
	tHost := tunnelTarget
	wsP := localWsPort
	trP := localTrPort
	tunnelMu.Unlock()

	payload := StatusPayload{
		Started:       isStarted,
		State:         st,
		AuthURL:       authURL,
		IP4:           ip4Str,
		IP6:           ip6Str,
		Hostname:      hName,
		Error:         errStr,
		TunnelActive:  tActive,
		TargetHost:    tHost,
		LocalWsPort:   wsP,
		LocalTurnPort: trP,
	}
	b, _ := json.Marshal(payload)
	return string(b)
}

// StartLogin initiates interactive browser authentication and returns the auth URL when available.
func StartLogin() (string, error) {
	mu.Lock()
	ts := server
	ctx := rootCtx
	mu.Unlock()
	if ts == nil || ctx == nil {
		return "", errors.New("tailscale bridge is not started")
	}

	lc, err := ts.LocalClient()
	if err != nil {
		return "", err
	}
	reqCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()

	if err := lc.StartLoginInteractive(reqCtx); err != nil {
		return "", err
	}

	deadline := time.Now().Add(8 * time.Second)
	for time.Now().Before(deadline) {
		mu.Lock()
		url := curAuthURL
		st := curState
		mu.Unlock()
		if url != "" {
			return url, nil
		}
		if st == "Running" {
			return "", nil
		}
		time.Sleep(150 * time.Millisecond)
	}
	return "", nil
}

// Logout logs out of the current Tailscale account and stops any active tunnels.
func Logout() error {
	StopTunnel()

	mu.Lock()
	ts := server
	ctx := rootCtx
	mu.Unlock()
	if ts == nil || ctx == nil {
		return nil
	}

	lc, err := ts.LocalClient()
	if err != nil {
		return err
	}
	reqCtx, cancel := context.WithTimeout(ctx, 8*time.Second)
	defer cancel()
	if err := lc.Logout(reqCtx); err != nil {
		return err
	}

	mu.Lock()
	curIP4 = ""
	curIP6 = ""
	curAuthURL = ""
	curState = "NeedsLogin"
	curErr = ""
	mu.Unlock()
	return nil
}

// ListPeers returns a JSON array of Tailscale peers on the tailnet.
func ListPeers() string {
	mu.Lock()
	ts := server
	ctx := rootCtx
	mu.Unlock()
	if ts == nil || ctx == nil {
		return "[]"
	}

	lc, err := ts.LocalClient()
	if err != nil {
		return "[]"
	}
	reqCtx, cancel := context.WithTimeout(ctx, 3*time.Second)
	defer cancel()
	status, err := lc.Status(reqCtx)
	if err != nil || status == nil {
		return "[]"
	}

	peers := make([]PeerInfo, 0, len(status.Peer))
	for _, ps := range status.Peer {
		if ps == nil {
			continue
		}
		var ip4 string
		for _, addr := range ps.TailscaleIPs {
			if addr.Is4() {
				ip4 = addr.String()
				break
			}
		}
		if ip4 == "" {
			continue
		}
		peers = append(peers, PeerInfo{
			ID:       string(ps.ID),
			HostName: ps.HostName,
			DNSName:  strings.TrimSuffix(ps.DNSName, "."),
			IP4:      ip4,
			OS:       ps.OS,
			Online:   ps.Online,
		})
	}

	sort.Slice(peers, func(i, j int) bool {
		if peers[i].Online != peers[j].Online {
			return peers[i].Online
		}
		winI := strings.EqualFold(peers[i].OS, "windows")
		winJ := strings.EqualFold(peers[j].OS, "windows")
		if winI != winJ {
			return winI
		}
		return strings.ToLower(peers[i].HostName) < strings.ToLower(peers[j].HostName)
	})

	b, err := json.Marshal(peers)
	if err != nil {
		return "[]"
	}
	return string(b)
}

// StartTunnel opens local 127.0.0.1 TCP (WS) and UDP (TURN) forwarders to targetHost over tsnet.
func StartTunnel(targetHost string, remoteWsPort, remoteTurnPort int) (string, error) {
	targetHost = strings.TrimSpace(targetHost)
	if targetHost == "" {
		return "", errors.New("targetHost is required")
	}
	if remoteWsPort <= 0 {
		remoteWsPort = 8443
	}
	if remoteTurnPort <= 0 {
		remoteTurnPort = 3478
	}

	mu.Lock()
	ts := server
	baseCtx := rootCtx
	mu.Unlock()
	if ts == nil || baseCtx == nil {
		return "", errors.New("tailscale bridge is not started")
	}

	tunnelMu.Lock()
	if wsListener != nil && udpSock != nil &&
		tunnelTarget == targetHost &&
		tunnelWsRem == remoteWsPort &&
		tunnelTrRem == remoteTurnPort {
		b, _ := json.Marshal(TunnelPorts{WsPort: localWsPort, TurnPort: localTrPort})
		tunnelMu.Unlock()
		return string(b), nil
	}
	tunnelMu.Unlock()

	StopTunnel()

	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return "", fmt.Errorf("listen local ws forwarder: %w", err)
	}
	pc, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		_ = ln.Close()
		return "", fmt.Errorf("listen local turn forwarder: %w", err)
	}

	wsAddr := ln.Addr().(*net.TCPAddr)
	udpAddr := pc.LocalAddr().(*net.UDPAddr)

	tCtx, tCancel := context.WithCancel(baseCtx)
	tunnelMu.Lock()
	tunnelCtx = tCtx
	tunnelStop = tCancel
	tunnelTarget = targetHost
	tunnelWsRem = remoteWsPort
	tunnelTrRem = remoteTurnPort
	wsListener = ln
	udpSock = pc
	localWsPort = wsAddr.Port
	localTrPort = udpAddr.Port
	tunnelMu.Unlock()

	wsTarget := net.JoinHostPort(targetHost, strconv.Itoa(remoteWsPort))
	turnTarget := net.JoinHostPort(targetHost, strconv.Itoa(remoteTurnPort))

	go serveTCPForward(tCtx, ts, ln, wsTarget)
	go serveUDPForward(tCtx, ts, pc, turnTarget)

	b, _ := json.Marshal(TunnelPorts{WsPort: wsAddr.Port, TurnPort: udpAddr.Port})
	return string(b), nil
}

// StopTunnel closes local forwarder sockets.
func StopTunnel() {
	tunnelMu.Lock()
	cancel := tunnelStop
	ln := wsListener
	pc := udpSock
	tunnelStop = nil
	tunnelCtx = nil
	wsListener = nil
	udpSock = nil
	tunnelTarget = ""
	tunnelWsRem = 0
	tunnelTrRem = 0
	localWsPort = 0
	localTrPort = 0
	tunnelMu.Unlock()

	if cancel != nil {
		cancel()
	}
	if ln != nil {
		_ = ln.Close()
	}
	if pc != nil {
		_ = pc.Close()
	}
}

func GetLocalWsPort() int {
	tunnelMu.Lock()
	defer tunnelMu.Unlock()
	return localWsPort
}

func GetLocalTurnPort() int {
	tunnelMu.Lock()
	defer tunnelMu.Unlock()
	return localTrPort
}

func serveTCPForward(ctx context.Context, ts *tsnet.Server, ln net.Listener, remoteAddr string) {
	for {
		localConn, err := ln.Accept()
		if err != nil {
			return
		}
		go func(lc net.Conn) {
			defer lc.Close()
			dialCtx, cancel := context.WithTimeout(ctx, 12*time.Second)
			remoteConn, err := ts.Dial(dialCtx, "tcp", remoteAddr)
			cancel()
			if err != nil {
				return
			}
			defer remoteConn.Close()

			done := make(chan struct{}, 2)
			go func() {
				_, _ = io.Copy(remoteConn, lc)
				done <- struct{}{}
			}()
			go func() {
				_, _ = io.Copy(lc, remoteConn)
				done <- struct{}{}
			}()
			<-done
		}(localConn)
	}
}

func serveUDPForward(ctx context.Context, ts *tsnet.Server, pc net.PacketConn, remoteAddr string) {
	var sessMu sync.Mutex
	sessions := make(map[string]*udpSession)

	cleanupTicker := time.NewTicker(30 * time.Second)
	defer cleanupTicker.Stop()

	go func() {
		for {
			select {
			case <-ctx.Done():
				sessMu.Lock()
				for k, s := range sessions {
					_ = s.remoteConn.Close()
					delete(sessions, k)
				}
				sessMu.Unlock()
				return
			case <-cleanupTicker.C:
				cutoff := time.Now().Add(-2 * time.Minute)
				sessMu.Lock()
				for k, s := range sessions {
					if s.lastActive.Before(cutoff) {
						_ = s.remoteConn.Close()
						delete(sessions, k)
					}
				}
				sessMu.Unlock()
			}
		}
	}()

	buf := make([]byte, 64*1024)
	for {
		n, clientAddr, err := pc.ReadFrom(buf)
		if err != nil {
			return
		}
		key := clientAddr.String()
		pkt := make([]byte, n)
		copy(pkt, buf[:n])

		sessMu.Lock()
		s, ok := sessions[key]
		if !ok {
			dialCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
			rc, derr := ts.Dial(dialCtx, "udp", remoteAddr)
			cancel()
			if derr != nil {
				sessMu.Unlock()
				continue
			}
			s = &udpSession{
				clientAddr: clientAddr,
				remoteConn: rc,
				lastActive: time.Now(),
			}
			sessions[key] = s
			go func(sessionKey string, sess *udpSession) {
				rbuf := make([]byte, 64*1024)
				for {
					m, rerr := sess.remoteConn.Read(rbuf)
					if rerr != nil {
						sessMu.Lock()
						if cur, exists := sessions[sessionKey]; exists && cur == sess {
							delete(sessions, sessionKey)
						}
						sessMu.Unlock()
						_ = sess.remoteConn.Close()
						return
					}
					sessMu.Lock()
					sess.lastActive = time.Now()
					sessMu.Unlock()
					_, _ = pc.WriteTo(rbuf[:m], sess.clientAddr)
				}
			}(key, s)
		} else {
			s.lastActive = time.Now()
		}
		rc := s.remoteConn
		sessMu.Unlock()

		if _, werr := rc.Write(pkt); werr != nil {
			_ = rc.Close()
		}
	}
}

func watchIPNBus(ctx context.Context, ts *tsnet.Server) {
	for ctx.Err() == nil {
		lc, err := ts.LocalClient()
		if err != nil {
			time.Sleep(300 * time.Millisecond)
			continue
		}
		watcher, err := lc.WatchIPNBus(ctx, ipn.NotifyInitialState)
		if err != nil {
			time.Sleep(500 * time.Millisecond)
			continue
		}
		for ctx.Err() == nil {
			n, err := watcher.Next()
			if err != nil {
				break
			}
			ip4, ip6 := ts.TailscaleIPs()
			mu.Lock()
			if n.State != nil {
				curState = n.State.String()
				if *n.State == ipn.Running {
					curAuthURL = ""
					curErr = ""
				}
			}
			if n.BrowseToURL != nil && *n.BrowseToURL != "" {
				curAuthURL = *n.BrowseToURL
			}
			if n.LoginFinished != nil {
				curAuthURL = ""
				curErr = ""
			}
			if n.ErrMessage != nil && *n.ErrMessage != "" {
				curErr = *n.ErrMessage
			}
			if ip4.IsValid() {
				curIP4 = ip4.String()
			}
			if ip6.IsValid() {
				curIP6 = ip6.String()
			}
			mu.Unlock()
		}
		_ = watcher.Close()
	}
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
		return "android-controller"
	}
	if len(out) > 48 {
		out = out[:48]
	}
	return out
}
