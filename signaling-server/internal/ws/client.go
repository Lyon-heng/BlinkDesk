package ws

import (
	"context"
	"encoding/json"
	"errors"
	"sync"
	"time"

	"github.com/agilecapsule/p2p-remote-pc/signaling-server/internal/protocol"
	"github.com/coder/websocket"
)

const sendQueueCapacity = 128

// connEntry wraps a single active WebSocket client or PC host connection.
type connEntry struct {
	id         string
	remoteIP   string
	conn       *websocket.Conn
	sendCh     chan []byte
	closeOnce  sync.Once
	cancelFunc context.CancelFunc
	role       string // "", "host", "client"
	deviceID   string
}

func newConnEntry(id, remoteIP string, conn *websocket.Conn, cancel context.CancelFunc) *connEntry {
	return &connEntry{
		id:         id,
		remoteIP:   remoteIP,
		conn:       conn,
		sendCh:     make(chan []byte, sendQueueCapacity),
		cancelFunc: cancel,
	}
}

func (c *connEntry) enqueue(msg protocol.Message) error {
	raw, err := json.Marshal(msg)
	if err != nil {
		return err
	}
	select {
	case c.sendCh <- raw:
		return nil
	default:
		return errors.New("outbound send queue full")
	}
}

func (c *connEntry) close(code websocket.StatusCode, reason string) {
	c.closeOnce.Do(func() {
		c.cancelFunc()
		_ = c.conn.Close(code, reason)
	})
}

func (c *connEntry) writeLoop(ctx context.Context) {
	for {
		select {
		case <-ctx.Done():
			return
		case data := <-c.sendCh:
			wCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
			err := c.conn.Write(wCtx, websocket.MessageText, data)
			cancel()
			if err != nil {
				c.close(websocket.StatusGoingAway, "write failed")
				return
			}
		}
	}
}
