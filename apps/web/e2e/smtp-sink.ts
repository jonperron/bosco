import { createServer } from 'node:net';
import type { Server } from 'node:net';

/** One mail the sink took: its recipient and its decoded text body. */
export interface CapturedMail {
  to: string;
  body: string;
}

/** Decodes a plain-text MIME body the way lettre may have encoded it. */
function decodeBody(message: string): string {
  const split = message.indexOf('\r\n\r\n');
  const headers = message.slice(0, split).toLowerCase();
  const body = message.slice(split + 4);
  if (headers.includes('content-transfer-encoding: base64')) {
    return Buffer.from(body.replace(/\s+/g, ''), 'base64').toString('utf8');
  }
  if (headers.includes('content-transfer-encoding: quoted-printable')) {
    const bytes = body
      .replace(/=\r\n/g, '')
      .replace(/=([0-9A-F]{2})/gi, (_, hex: string) => String.fromCharCode(parseInt(hex, 16)));
    return Buffer.from(bytes, 'latin1').toString('utf8');
  }
  return body;
}

/**
 * A loopback SMTP server that accepts every mail and keeps it: the e2e server's SMTP_URL points
 * here, so a test can read the links Bosco mails. Plain SMTP, no TLS, no auth (loopback only,
 * which the API allows for plain smtp://).
 */
export async function startSmtpSink(
  port: number,
): Promise<{ mails: CapturedMail[]; close: () => Promise<void> }> {
  const mails: CapturedMail[] = [];
  const server: Server = createServer((socket) => {
    let buffer = '';
    let inData = false;
    let to = '';
    socket.write('220 e2e sink\r\n');
    socket.on('data', (chunk) => {
      buffer += chunk.toString('latin1');
      for (;;) {
        if (inData) {
          const end = buffer.indexOf('\r\n.\r\n');
          if (end === -1) return;
          const message = buffer.slice(0, end).replace(/^\.\./gm, '.');
          buffer = buffer.slice(end + 5);
          inData = false;
          mails.push({ to, body: decodeBody(message) });
          socket.write('250 queued\r\n');
          continue;
        }
        const end = buffer.indexOf('\r\n');
        if (end === -1) return;
        const line = buffer.slice(0, end);
        buffer = buffer.slice(end + 2);
        const command = line.slice(0, 4).toUpperCase();
        if (command === 'MAIL') to = '';
        if (command === 'RCPT') to = /<([^>]*)>/.exec(line)?.[1] ?? '';
        if (command === 'DATA') {
          inData = true;
          socket.write('354 go ahead\r\n');
        } else if (command === 'QUIT') {
          socket.end('221 bye\r\n');
        } else {
          socket.write('250 ok\r\n');
        }
      }
    });
    socket.on('error', () => socket.destroy());
  });
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', resolve);
  });
  return {
    mails,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}
