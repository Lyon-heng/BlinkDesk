package ws

import (
	"context"
	"encoding/json"
	"log/slog"
	"math"
	"net"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/auth"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/config"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/protocol"
	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/registry"
	"github.com/coder/websocket"
)

// Server handles HTTP/WebSocket upgrades, heartbeat timeout sweeping, and pure signaling routing.
type Server struct {
	cfg     config.Config
	authSvc *auth.Service
	reg     registry.SessionRegistry
	logger  *slog.Logger

	connsMu sync.RWMutex
	conns   map[string]*connEntry
}

func NewServer(cfg config.Config, authSvc *auth.Service, reg registry.SessionRegistry, logger *slog.Logger) *Server {
	if logger == nil {
		logger = slog.Default()
	}
	return &Server{
		cfg:     cfg,
		authSvc: authSvc,
		reg:     reg,
		logger:  logger,
		conns:   make(map[string]*connEntry),
	}
}

func (s *Server) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("/ws", s.handleWebSocket)
	mux.HandleFunc("/healthz", s.handleHealthz)
	return mux
}

// RunHeartbeatSweeper periodically removes PC devices that missed HeartbeatTimeout
// and reaps expired sessions.
func (s *Server) RunHeartbeatSweeper(ctx context.Context) {
	interval := s.cfg.SweepInterval
	if interval <= 0 {
		interval = 5 * time.Second
	}
	ticker := time.NewTicker(interval)
	defer ticker.Stop()

	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			expiredConns, notices := s.reg.SweepTimedOutDevices(ctx, s.cfg.HeartbeatTimeout)
			for _, connID := range expiredConns {
				s.logger.Warn("evicting timed-out PC device", "conn_id", connID)
				s.connsMu.RLock()
				entry := s.conns[connID]
				s.connsMu.RUnlock()
				if entry != nil {
					entry.close(websocket.StatusPolicyViolation, "heartbeat timeout")
				}
			}
			for _, n := range notices {
				s.sendToConnID(n.TargetConnID, protocol.TypeDisconnect, "", n.SessionID, protocol.DisconnectPayload{
					Reason: n.Reason,
				})
			}
		}
	}
}

func (s *Server) handleHealthz(w http.ResponseWriter, _ *http.Request) {
	s.connsMu.RLock()
	activeConns := len(s.conns)
	s.connsMu.RUnlock()

	devices := s.reg.QueryDevices(context.Background(), "", true)
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]any{
		"status":             "ok",
		"active_connections": activeConns,
		"online_devices":     len(devices),
		"server_time_ms":     time.Now().UnixMilli(),
	})
}

func (s *Server) handleWebSocket(w http.ResponseWriter, r *http.Request) {
	// Enforce Origin checks for browsers whenever Origin header is sent; native clients pass cleanly.
	opts := &websocket.AcceptOptions{
		InsecureSkipVerify: false,
		OriginPatterns:     s.cfg.AllowedOrigins,
	}
	conn, err := websocket.Accept(w, r, opts)
	if err != nil {
		s.logger.Warn("websocket accept failed", "err", err, "remote", r.RemoteAddr)
		return
	}

	conn.SetReadLimit(s.cfg.MaxMessageBytes)
	connID, err := s.authSvc.NewID("conn")
	if err != nil {
		_ = conn.Close(websocket.StatusInternalError, "id allocation failed")
		return
	}

	ctx, cancel := context.WithCancel(r.Context())
	entry := newConnEntry(connID, extractClientIP(r, s.cfg.TrustedProxies), conn, cancel)

	s.connsMu.Lock()
	s.conns[connID] = entry
	s.connsMu.Unlock()

	defer s.cleanupConnection(entry)

	go entry.writeLoop(ctx)
	s.readLoop(ctx, entry)
}

func (s *Server) readLoop(ctx context.Context, entry *connEntry) {
	readTimeout := s.cfg.HeartbeatTimeout
	if readTimeout <= 0 {
		readTimeout = 45 * time.Second
	}

	for {
		rCtx, cancel := context.WithTimeout(ctx, readTimeout)
		msgType, data, err := entry.conn.Read(rCtx)
		cancel()
		if err != nil {
			return
		}
		// Never forward binary/media frames through signaling WebSocket.
		if msgType != websocket.MessageText {
			s.sendToEntry(entry, protocol.TypeDisconnect, "", "", protocol.DisconnectPayload{
				Reason: "FORBIDDEN_MEDIA_FRAME",
				Error:  "signaling channel accepts JSON text only; media frames are forbidden",
			})
			entry.close(websocket.StatusUnsupportedData, "binary media forbidden on signaling")
			return
		}

		var msg protocol.Message
		if err := json.Unmarshal(data, &msg); err != nil {
			s.sendToEntry(entry, protocol.TypeDisconnect, "", "", protocol.DisconnectPayload{
				Reason: "MALFORMED_JSON",
				Error:  "invalid JSON signaling message",
			})
			continue
		}

		// Anti-replay timestamp skew validation when ts_ms is supplied
		if s.cfg.MaxMessageSkew > 0 && msg.TsMs > 0 {
			diff := time.Duration(math.Abs(float64(time.Now().UnixMilli()-msg.TsMs))) * time.Millisecond
			if diff > s.cfg.MaxMessageSkew {
				s.logger.Warn("dropping stale signaling frame", "type", msg.Type, "skew", diff.String(), "conn_id", entry.id)
				s.sendToEntry(entry, protocol.TypeDisconnect, msg.RequestID, msg.SessionID, protocol.DisconnectPayload{
					Reason: "STALE_MESSAGE_TIMESTAMP",
					Error:  "message timestamp outside allowed skew window",
				})
				continue
			}
		}

		s.dispatch(ctx, entry, msg)
	}
}

func (s *Server) cleanupConnection(entry *connEntry) {
	entry.close(websocket.StatusNormalClosure, "connection closed")

	s.connsMu.Lock()
	delete(s.conns, entry.id)
	s.connsMu.Unlock()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	notices := s.reg.RemoveConnection(ctx, entry.id, "PEER_CONNECTION_LOST")
	for _, n := range notices {
		s.sendToConnID(n.TargetConnID, protocol.TypeDisconnect, "", n.SessionID, protocol.DisconnectPayload{
			Reason: n.Reason,
		})
	}
}

func (s *Server) sendToEntry(entry *connEntry, msgType, reqID, sessionID string, payload any) {
	msg, err := protocol.NewMessage(msgType, reqID, sessionID, payload)
	if err != nil {
		return
	}
	if err := entry.enqueue(msg); err != nil {
		s.logger.Warn("closing slow consumer", "conn_id", entry.id, "err", err)
		entry.close(websocket.StatusPolicyViolation, "slow consumer")
	}
}

func (s *Server) sendToConnID(connID, msgType, reqID, sessionID string, payload any) bool {
	s.connsMu.RLock()
	target, ok := s.conns[connID]
	s.connsMu.RUnlock()
	if !ok {
		return false
	}
	s.sendToEntry(target, msgType, reqID, sessionID, payload)
	return true
}

func extractClientIP(r *http.Request, trustedProxies []*net.IPNet) string {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	remoteIP := net.ParseIP(host)
	if remoteIP != nil && isTrustedProxy(remoteIP, trustedProxies) {
		if xff := r.Header.Get("X-Forwarded-For"); xff != "" {
			parts := strings.Split(xff, ",")
			if ip := strings.TrimSpace(parts[0]); ip != "" && net.ParseIP(ip) != nil {
				return ip
			}
		}
	}
	return host
}

func isTrustedProxy(ip net.IP, nets []*net.IPNet) bool {
	for _, n := range nets {
		if n.Contains(ip) {
			return true
		}
	}
	return false
}
