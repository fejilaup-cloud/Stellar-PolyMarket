/**
 * Integration tests for CORS configuration (fix #222).
 *
 * We build a minimal Express app that mirrors the CORS logic from index.js
 * so we can test it without pulling in Firebase Admin SDK or other heavy deps.
 */

const express = require('express');
const cors = require('cors');
const request = require('supertest');

function buildApp(envOverrides = {}) {
  const savedEnv = { ...process.env };
  Object.assign(process.env, envOverrides);

  const allowedOrigins = process.env.ALLOWED_ORIGINS
    ? process.env.ALLOWED_ORIGINS.split(',').map((o) => o.trim())
    : process.env.NODE_ENV === 'production'
      ? []
      : ['http://localhost:3000'];

  const app = express();
  app.use(
    cors({
      origin: (origin, callback) => {
        if (!origin || allowedOrigins.includes(origin)) return callback(null, true);
        callback(new Error('CORS: origin not allowed'));
      },
    })
  );
  app.get('/ping', (_req, res) => res.json({ ok: true }));

  // Restore env after building.
  Object.keys(envOverrides).forEach((k) => {
    if (savedEnv[k] === undefined) delete process.env[k];
    else process.env[k] = savedEnv[k];
  });

  return app;
}

describe('CORS configuration', () => {
  describe('development mode (NODE_ENV != production)', () => {
    let app;
    beforeAll(() => {
      app = buildApp({ NODE_ENV: 'development', ALLOWED_ORIGINS: '' });
    });

    test('allows requests from http://localhost:3000', async () => {
      const res = await request(app)
        .get('/ping')
        .set('Origin', 'http://localhost:3000');
      expect(res.status).toBe(200);
      expect(res.headers['access-control-allow-origin']).toBe('http://localhost:3000');
    });

    test('rejects requests from an unlisted origin', async () => {
      const res = await request(app)
        .get('/ping')
        .set('Origin', 'https://evil.example.com');
      expect(res.headers['access-control-allow-origin']).toBeUndefined();
    });

    test('allows requests with no Origin header (server-to-server)', async () => {
      const res = await request(app).get('/ping');
      expect(res.status).toBe(200);
    });
  });

  describe('ALLOWED_ORIGINS env var', () => {
    let app;
    beforeAll(() => {
      app = buildApp({
        NODE_ENV: 'production',
        ALLOWED_ORIGINS: 'https://app.stellapolymarket.com,https://staging.stellapolymarket.com',
      });
    });

    test('allows a listed origin', async () => {
      const res = await request(app)
        .get('/ping')
        .set('Origin', 'https://app.stellapolymarket.com');
      expect(res.status).toBe(200);
      expect(res.headers['access-control-allow-origin']).toBe(
        'https://app.stellapolymarket.com'
      );
    });

    test('allows a second listed origin', async () => {
      const res = await request(app)
        .get('/ping')
        .set('Origin', 'https://staging.stellapolymarket.com');
      expect(res.status).toBe(200);
    });

    test('rejects an unlisted origin in production', async () => {
      const res = await request(app)
        .get('/ping')
        .set('Origin', 'https://attacker.io');
      expect(res.headers['access-control-allow-origin']).toBeUndefined();
    });
  });

  describe('production mode with no ALLOWED_ORIGINS', () => {
    let app;
    beforeAll(() => {
      app = buildApp({ NODE_ENV: 'production', ALLOWED_ORIGINS: '' });
    });

    test('rejects all origins when ALLOWED_ORIGINS is empty', async () => {
      const res = await request(app)
        .get('/ping')
        .set('Origin', 'https://anything.com');
      expect(res.headers['access-control-allow-origin']).toBeUndefined();
    });
  });
});
