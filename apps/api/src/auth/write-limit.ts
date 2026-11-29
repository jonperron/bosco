import { Injectable, Logger } from '@nestjs/common';

/**
 * Fixed on purpose (no knob): writes one account may send per window. Far above what a manager
 * types, low enough that one account cannot keep the 10-connection database pool busy.
 */
export const WRITE_LIMIT = 60;
export const WRITE_WINDOW_MS = 60_000;

interface Window {
  readonly start: number;
  count: number;
  logged: boolean;
}

/**
 * Per-account fixed window on write requests, keyed by account id (not IP: local mode and proxies
 * share one).
 * shortcut: in-memory, one API instance per install; a multi-instance deploy needs a shared store
 * (Postgres or Redis) so the limit holds across instances.
 */
@Injectable()
export class WriteLimiter {
  private readonly logger = new Logger(WriteLimiter.name);
  private readonly windows = new Map<string, Window>();
  private lastSweep = 0;

  /**
   * Counts one write: null if allowed, else the whole seconds until the account may write again.
   * The clock is monotonic: a wall-clock step back must not stretch a window.
   */
  hit(accountId: string, now = performance.now()): number | null {
    this.evictIdle(now);
    const current = this.windows.get(accountId);
    if (current === undefined || now - current.start >= WRITE_WINDOW_MS) {
      this.windows.set(accountId, { start: now, count: 1, logged: false });
      return null;
    }
    if (current.count >= WRITE_LIMIT) {
      // Once per window, so an operator sees a flood without one line per refused request.
      if (!current.logged) this.logger.warn(`Write limit reached by account ${accountId}`);
      current.logged = true;
      return Math.ceil((current.start + WRITE_WINDOW_MS - now) / 1000);
    }
    current.count += 1;
    return null;
  }

  /** Accounts tracked; for tests. */
  get size(): number {
    return this.windows.size;
  }

  /** At most once per window: drops every account whose window has passed. */
  private evictIdle(now: number): void {
    if (now - this.lastSweep < WRITE_WINDOW_MS) return;
    this.lastSweep = now;
    for (const [accountId, window] of this.windows) {
      if (now - window.start >= WRITE_WINDOW_MS) this.windows.delete(accountId);
    }
  }
}
