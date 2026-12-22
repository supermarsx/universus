(() => {
  'use strict';

  const apiPrefix = document.querySelector('meta[name="api-prefix"]')?.content || '/game-api';
  const $ = (selector, root = document) => root.querySelector(selector);
  const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));
  const escapeHtml = (value) => String(value ?? '').replace(/[&<>"]/g, (character) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'
  })[character]);
  const formatNumber = (value) => new Intl.NumberFormat().format(Number(value || 0));
  const numeric = (value) => Number.isFinite(Number(value)) ? Number(value) : 0;
  const formatDuration = (seconds) => {
    const total = Math.max(0, Number(seconds || 0));
    const hours = Math.floor(total / 3600);
    const minutes = Math.floor((total % 3600) / 60);
    const secs = Math.floor(total % 60);
    return [hours && `${hours}h`, (hours || minutes) && `${minutes}m`, `${secs}s`].filter(Boolean).join(' ');
  };
  const pretty = (value) => String(value ?? '')
    .replace(/([a-z])([A-Z])/g, '$1 $2')
    .replace(/[_-]+/g, ' ')
    .replace(/^./, (character) => character.toUpperCase());

  const NOT_AVAILABLE = 'This feature is not available yet.';

  async function api(path, options = {}) {
    const headers = new Headers(options.headers || {});
    headers.set('Accept', 'application/json');
    if (options.body && !headers.has('Content-Type')) headers.set('Content-Type', 'application/json');

    const response = await fetch(`${apiPrefix}${path}`, { ...options, headers, credentials: 'same-origin' });
    const type = response.headers.get('content-type') || '';
    const payload = type.includes('application/json') ? await response.json() : null;
    if (!response.ok || payload?.success === false) {
      const error = new Error(response.status === 501 ? NOT_AVAILABLE : payload?.error || `Request failed with status ${response.status}`);
      error.status = response.status;
      error.code = payload?.code || 'request_failed';
      throw error;
    }
    return payload && Object.prototype.hasOwnProperty.call(payload, 'data') ? payload.data : payload;
  }

  function loading(target, label) {
    target?.setAttribute('aria-busy', 'true');
    if (target) target.innerHTML = `<div class="loading-state"><span class="spinner" aria-hidden="true"></span>${escapeHtml(label)}</div>`;
  }

  function failure(target, error, retry) {
    if (!target) return;
    target.setAttribute('aria-busy', 'false');
    if (error?.status === 501) {
      target.innerHTML = `<div class="empty-state" role="status">${escapeHtml(NOT_AVAILABLE)}</div>`;
      return;
    }
    target.innerHTML = `<div class="error-state" role="alert"><strong>Could not load this view.</strong><span>${escapeHtml(error.message || error)}</span><button type="button" class="secondary retry-view">Try again</button></div>`;
    $('.retry-view', target)?.addEventListener('click', retry, { once: true });
  }

  function finish(target) {
    target?.setAttribute('aria-busy', 'false');
  }

  function feedback(form, message, isError = false) {
    const node = $('.form-feedback', form) || form.nextElementSibling;
    if (!node) return;
    node.textContent = message;
    node.classList.toggle('is-error', isError);
  }

  function jsonBody(value) {
    return JSON.stringify(value);
  }

  const SHIP_CATALOG = [
    ['smallCargo', 'Small Cargo'], ['largeCargo', 'Large Cargo'],
    ['lightFighter', 'Light Fighter'], ['heavyFighter', 'Heavy Fighter'],
    ['cruiser', 'Cruiser'], ['battleship', 'Battleship'],
    ['battlecruiser', 'Battlecruiser'], ['bomber', 'Bomber'],
    ['destroyer', 'Destroyer'], ['deathstar', 'Deathstar'],
    ['recycler', 'Recycler'], ['espionageProbe', 'Espionage Probe'],
    ['solarSatellite', 'Solar Satellite'], ['colonyShip', 'Colony Ship']
  ].map(([shipType, name]) => ({ shipType, name }));

  const safeAssetPath = (value) => {
    const path = String(value || '');
    return /^\/assets\/[A-Za-z0-9_./-]+$/.test(path) && !path.includes('..') ? path : '';
  };
  const signed = (value) => `${numeric(value) >= 0 ? '+' : '−'}${formatNumber(Math.abs(numeric(value)))}`;

  async function captureApi(path, options = {}) {
    try { return { ok: true, value: await api(path, options) }; }
    catch (error) { return { ok: false, error: error.message || String(error) }; }
  }

  async function withButtonLock(button, task) {
    if (!button || button.dataset.pending === 'true') return;
    button.dataset.pending = 'true';
    button.disabled = true;
    button.setAttribute('aria-disabled', 'true');
    try { await task(); }
    finally {
      button.dataset.pending = 'false';
      button.disabled = false;
      button.removeAttribute('aria-disabled');
    }
  }

