package auth

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha1"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/protocol"
)

const nonceTTL = 60 * time.Second

type challengeNonceEntry struct {
	connID    string
	deviceID  string
	expiresAt time.Time
}

// Service handles Coturn ephemeral REST API credentials, single-use anti-replay nonces,
// bounded sliding-window rate limiting, and legacy secret fallback verification.
type Service struct {
	stunURLs         []string
	turnURLs         []string
	turnStaticSecret string
	turnCredTTL      time.Duration
	turnUsername     string
	turnPassword     string

	nowFn func() time.Time

	rateMu         sync.Mutex
	maxAuthPerMin  int
	maxQueryPerMin int
	authBuckets    map[string][]time.Time
	queryBuckets   map[string][]time.Time

	nonceMu sync.Mutex
	nonces  map[string]challengeNonceEntry
}

func NewService(
	stunURLs, turnURLs []string,
	turnUsername, turnPassword, turnStaticSecret string,
	turnCredTTL time.Duration,
	maxAuthPerMin, maxQueryPerMin int,
) (*Service, error) {
	if turnStaticSecret == "" && (turnUsername == "" || turnPassword == "") {
		return nil, errors.New("turnStaticSecret or turnUsername/turnPassword must not be empty")
	}
	if turnCredTTL <= 0 {
		turnCredTTL = time.Hour
	}
	if maxAuthPerMin <= 0 {
		maxAuthPerMin = 20
	}
	if maxQueryPerMin <= 0 {
		maxQueryPerMin = 30
	}
	return &Service{
		stunURLs:         append([]string(nil), stunURLs...),
		turnURLs:         append([]string(nil), turnURLs...),
		turnStaticSecret: turnStaticSecret,
		turnCredTTL:      turnCredTTL,
		turnUsername:     turnUsername,
		turnPassword:     turnPassword,
		nowFn:            time.Now,
		maxAuthPerMin:    maxAuthPerMin,
		maxQueryPerMin:   maxQueryPerMin,
		authBuckets:      make(map[string][]time.Time),
		queryBuckets:     make(map[string][]time.Time),
		nonces:           make(map[string]challengeNonceEntry),
	}, nil
}

func (s *Service) NewID(prefix string) (string, error) {
	h, err := RandomHex(16)
	if err != nil {
		return "", err
	}
	return prefix + "_" + h, nil
}

func (s *Service) NewSessionToken() (string, error) {
	return RandomHex(32)
}

func RandomHex(n int) (string, error) {
	buf := make([]byte, n)
	if _, err := rand.Read(buf); err != nil {
		return "", err
	}
	return hex.EncodeToString(buf), nil
}

// IssueNonce issues a single-use 16-byte challenge nonce bound to (connID, deviceID) with a 60s TTL.
func (s *Service) IssueNonce(connID, deviceID string) (string, error) {
	nonceHex, err := RandomHex(16)
	if err != nil {
		return "", err
	}
	now := s.nowFn()
	s.nonceMu.Lock()
	defer s.nonceMu.Unlock()

	if len(s.nonces) > 4096 {
		for k, v := range s.nonces {
			if now.After(v.expiresAt) {
				delete(s.nonces, k)
			}
		}
	}
	s.nonces[nonceHex] = challengeNonceEntry{
		connID:    connID,
		deviceID:  deviceID,
		expiresAt: now.Add(nonceTTL),
	}
	return nonceHex, nil
}

// ConsumeNonce atomically verifies and deletes a single-use challenge nonce.
func (s *Service) ConsumeNonce(nonceHex, connID, deviceID string) bool {
	if nonceHex == "" {
		return false
	}
	now := s.nowFn()
	s.nonceMu.Lock()
	defer s.nonceMu.Unlock()

	entry, ok := s.nonces[nonceHex]
	if !ok {
		return false
	}
	delete(s.nonces, nonceHex)
	if now.After(entry.expiresAt) {
		return false
	}
	return entry.connID == connID && entry.deviceID == deviceID
}

// HashDeviceSecret computes salted SHA-256 over legacy plaintext secrets (deprecated; ZK hosts omit secret).
func HashDeviceSecret(secret string) (salt [16]byte, digest [32]byte, err error) {
	if _, err = rand.Read(salt[:]); err != nil {
		return salt, digest, err
	}
	digest = computeSaltedSHA256(salt[:], secret)
	return salt, digest, nil
}

// VerifyDeviceSecret validates legacy controller-supplied password in constant time.
func VerifyDeviceSecret(password string, salt []byte, expectedDigest []byte) bool {
	if password == "" || len(salt) != 16 || len(expectedDigest) != 32 {
		return false
	}
	actual := computeSaltedSHA256(salt, password)
	return subtle.ConstantTimeCompare(actual[:], expectedDigest) == 1
}

func computeSaltedSHA256(salt []byte, secret string) [32]byte {
	h := sha256.New()
	_, _ = h.Write(salt)
	_, _ = h.Write([]byte(secret))
	var out [32]byte
	copy(out[:], h.Sum(nil))
	return out
}

// IceServers returns STUN and ephemeral Coturn TURN REST API credentials scoped to sessionID/peer.
func (s *Service) IceServers(scopeID string) []protocol.IceServer {
	var servers []protocol.IceServer
	if len(s.stunURLs) > 0 {
		servers = append(servers, protocol.IceServer{
			URLs: append([]string(nil), s.stunURLs...),
		})
	}
	if len(s.turnURLs) > 0 {
		user, cred := s.turnCredentials(scopeID)
		servers = append(servers, protocol.IceServer{
			URLs:       append([]string(nil), s.turnURLs...),
			Username:   user,
			Credential: cred,
		})
	}
	return servers
}

func (s *Service) turnCredentials(scopeID string) (username string, credential string) {
	if s.turnStaticSecret != "" {
		cleanScope := strings.ReplaceAll(strings.TrimSpace(scopeID), ":", "_")
		if cleanScope == "" {
			cleanScope = "anon"
		}
		expiry := s.nowFn().Add(s.turnCredTTL).Unix()
		username = fmt.Sprintf("%d:%s", expiry, cleanScope)
		mac := hmac.New(sha1.New, []byte(s.turnStaticSecret))
		_, _ = mac.Write([]byte(username))
		credential = base64.StdEncoding.EncodeToString(mac.Sum(nil))
		return username, credential
	}
	return s.turnUsername, s.turnPassword
}

func (s *Service) AllowAuthAttempt(key string) bool {
	return s.allowSlidingAttempt(s.authBuckets, key, s.maxAuthPerMin)
}

func (s *Service) AllowQueryAttempt(key string) bool {
	return s.allowSlidingAttempt(s.queryBuckets, key, s.maxQueryPerMin)
}

func (s *Service) allowSlidingAttempt(buckets map[string][]time.Time, key string, limit int) bool {
	now := s.nowFn()
	cutoff := now.Add(-1 * time.Minute)

	s.rateMu.Lock()
	defer s.rateMu.Unlock()

	if len(buckets) > 1024 {
		pruneExpiredBuckets(buckets, cutoff)
	}

	hist := buckets[key]
	kept := hist[:0]
	for _, ts := range hist {
		if ts.After(cutoff) {
			kept = append(kept, ts)
		}
	}
	if len(kept) >= limit {
		buckets[key] = kept
		return false
	}
	kept = append(kept, now)
	buckets[key] = kept
	return true
}

func pruneExpiredBuckets(buckets map[string][]time.Time, cutoff time.Time) {
	for k, hist := range buckets {
		kept := hist[:0]
		for _, ts := range hist {
			if ts.After(cutoff) {
				kept = append(kept, ts)
			}
		}
		if len(kept) == 0 {
			delete(buckets, k)
		} else {
			buckets[k] = kept
		}
	}
}
