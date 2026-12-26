// The living sky behind the pages for signing in: the band of the galaxy, stars
// in many depths, clouds of gas, a turning planet and its moon. `scene` says
// where everything is at a moment. Two drawers show it: `drawFine` with the
// graphics card, `drawLight` without one, ten times a second and for about a
// tenth of a processor core. A script of its own, which `sky_start.js` loads
// when the page is ready.
(() => {
  'use strict';

  const TURN = Math.PI * 2;
  /** Where the sun is, seen from planet and moon: right, up, towards us. */
  const LIGHT = ((x, y, z) => { const far = Math.hypot(x, y, z); return [x / far, y / far, z / far]; })(-.50, .84, .10);
  /** The surface picture reaches from the north pole to here. */
  const SOUTH = -.61;
  /** The axis of the planet leans to the side and towards us. */
  const LEAN = [-.06, .22];
  /** Seconds for one turn of the planet, and of the moon around it. */
  const DAY = 410;
  const MONTH = 600;
  const MOON_RADIUS = .026;
  /** The light drawer rests after this time without any input. */
  const REST = 3 * 60 * 1000;
  /** Points a second at which the far sky goes by. */
  const DRIFT = 5;
  const GROUND = [6, 6, 11];

  const smooth = (from, to, at) => { const part = Math.max(0, Math.min(1, (at - from) / (to - from))); return part * part * (3 - 2 * part); };
  const wrap = (value, size) => value - size * Math.floor(value / size);
  /** Winds blow along the bands, each at its own speed, and turn before they draw anything out. */
  const windAt = (north, time) => (.55 * Math.sin(north * 21) + .45 * Math.sin(north * 9 + 1)) * .10 * Math.sin(time / 45);

  // --- Where everything is ---------------------------------------------------

  /** Also in `shell.css`, for the still picture. */
  function layout(width, height) {
    const narrow = width < 768;
    const long = Math.max(width, height);
    const ball = { r: narrow ? width * .77 : height * .62 };
    ball.x = narrow ? width * .7 : Math.max(width * .8, Math.min(Math.max(16, width * .09), 176) + 432 + 30 + ball.r);
    ball.y = narrow ? height * .665 + ball.r : height * .76;
    const slope = narrow ? -1.22 : -.47;
    const axis = [Math.cos(slope), Math.sin(slope)];
    const across = [-axis[1], axis[0]];
    const middle = narrow ? [width * .36, height * .7] : [width * .5, height * .2];
    const off = [middle[0] - width / 2, middle[1] - height / 2];
    return {
      width, height, narrow, ball, axis, across, middle, slope,
      unit: long / 1100,
      /** Stars come round again after this length, out of sight. */
      long: width * Math.abs(axis[0]) + height * Math.abs(axis[1]) + 60,
      wide: width * Math.abs(across[0]) + height * Math.abs(across[1]) + 60,
      /** How far the band lies beside the middle of the window. */
      beside: off[0] * across[0] + off[1] * across[1]
    };
  }

  /** The moon, in radii of the planet: right, up, towards us. */
  function moonAt(time, narrow) {
    // Start just past the ascending node, clear of the limb and the sign-in form.
    const at = (.012 + time / MONTH) * TURN;
    const [along, out] = [Math.cos(at) * 1.35, Math.sin(at) * 1.35];
    if (narrow) return [-.25 * out, along, out * .968];
    return [along * -.62 + out * .196, along * .785 + out * .155, out * .968];
  }

  const HEAT = [[3300, .10], [4300, .20], [5600, .18], [7200, .16], [10500, .22], [21000, .14]];
  /** Colour of a glowing body, a little stronger than the eye sees it. */
  const COLOURS = HEAT.map(([kelvin]) => {
    const heat = kelvin / 100;
    const red = heat <= 66 ? 1 : 1.293 * (heat - 60) ** -.1332;
    const green = heat <= 66 ? .3901 * Math.log(heat) - .6318 : 1.13 * (heat - 60) ** -.0755;
    const blue = heat >= 66 ? 1 : .5432 * Math.log(heat - 10) - 1.1963;
    return [red, green, blue].map((part) => Math.max(0, Math.min(1, part)) ** 1.6);
  });
  function anyColour() {
    let left = Math.random();
    return Math.max(0, HEAT.findIndex(([, share]) => (left -= share) < 0));
  }
  /** Near stars are fewer and faster. Every other one belongs to the band. */
  function makeStars(count) {
    return Array.from({ length: count }, (_, index) => {
      const lamp = index < count * .016;
      const banded = !lamp && Math.random() < .45;
      const depth = lamp ? .35 + .65 * Math.random() : banded ? Math.random() * .4 : Math.random() ** 1.5;
      const bright = lamp ? .75 + .25 * Math.random() : .17 + .30 * Math.random() ** 2 + .45 * Math.random() ** 5 + .10 * depth;
      const spread = (Math.random() + Math.random() + Math.random() - 1.5) / 1.5;
      return { along: Math.random(), beside: banded ? spread * .42 : Math.random() * 2 - 1, banded, bright, colour: anyColour(), speed: DRIFT + 24 * depth * depth, pace: .7 + Math.random() * 1.6, phase: Math.random() * 40, size: lamp ? 1.2 + 1.3 * Math.random() ** 2 : .6 + .75 * bright };
    });
  }
  /** Faint and uneven. Bright stars are the calm ones. */
  const shimmer = (star, time) => 1 + (star.bright > .6 ? .02 : .05) * (Math.sin(time * star.pace + star.phase) * Math.sin(time * star.pace * .618 + star.phase * 2) + .4 * Math.sin(time * star.pace * 1.71 + star.phase * 3));
  function starAt(star, view, time) {
    const along = wrap(star.along * view.long - star.speed * time, view.long) - view.long / 2;
    const beside = star.banded ? view.beside + star.beside * 256 * view.unit : star.beside * view.wide / 2;
    return [view.width / 2 + view.axis[0] * along + view.across[0] * beside, view.height / 2 + view.axis[1] * along + view.across[1] * beside];
  }

  /** What happens seldom, and never at the same time of a visit. */
  function makeEvents() {
    let trail = null;
    let ship = null;
    let nextTrail = 2 + Math.random() * 3;
    let nextShip = 8 + Math.random() * 12;
    return (time, view) => {
      const { width, height } = view;
      if (!trail && time > nextTrail) {
        const turn = .3 + Math.random() * .5;
        const long = 130 + Math.random() * 170;
        const left = Math.random() < .5;
        trail = { x: width * (.1 + Math.random() * .8), y: height * (.02 + Math.random() * .2), dx: Math.cos(turn) * long * (left ? -1 : 1), dy: Math.sin(turn) * long, begun: time, lasts: .6 + Math.random() * .5, bright: .5 + Math.random() * .4 };
        nextTrail = time + 30 + Math.random() * 80;
      }
      if (!ship && time > nextShip) {
        ship = { right: Math.random() < .5, y: height * (.1 + Math.random() * .25), rise: (Math.random() - .5) * .12, begun: time, lasts: width / 26 };
        nextShip = time + 120 + Math.random() * 160;
      }
      const seen = { trail: null, ship: null };
      if (trail) {
        const part = (time - trail.begun) / trail.lasts;
        if (part >= 1) trail = null;
        else {
          const tail = Math.max(0, part - .38);
          seen.trail = { from: [trail.x + trail.dx * tail, trail.y + trail.dy * tail], to: [trail.x + trail.dx * part, trail.y + trail.dy * part], light: .12 * trail.bright * Math.sin(part * Math.PI) };
        }
      }
      if (ship) {
        const part = (time - ship.begun) / ship.lasts;
        if (part >= 1) ship = null;
        else {
          const angle = Math.atan2(ship.rise, 1);
          seen.ship = { at: [(ship.right ? part : 1 - part) * (width + 80) - 40, ship.y + (part - .5) * width * ship.rise], angle: ship.right ? angle : Math.PI - angle, light: .08 * Math.min(1, part * 12, (1 - part) * 12) };
        }
      }
      return seen;
    };
  }

  // --- With the graphics card ------------------------------------------------

  const COVER = `#version 300 es
    in vec2 corner;
    void main() { gl_Position = vec4(corner, 0, 1); }`;

  const SCENE = `#version 300 es
    precision highp float;
    uniform vec2 view, axis, middle, drift;
    uniform float scale, unit, spin, age, lod, trailLight;
    uniform vec3 ball, light, ground;
    uniform vec4 moon, trail, ship;
    uniform sampler2D surface, band, face;
    out vec4 color;
    float dither(vec2 p) { return fract(52.9829189 * fract(dot(p, vec2(.06711056, .00583715)))) - .5; }
    vec3 cloudsAt(vec2 q, float shift, float row) {
      // The picture has the band in its upper half and the near gas below.
      vec2 at = vec2((q.x + shift) / (1536. * unit) + .52, clamp(q.y / (512. * unit) + .5, .01, .99));
      return textureLod(band, vec2(1. - abs(fract(at.x * .5) * 2. - 1.), at.y * .5 + row), 0.).rgb;
    }
    vec3 surfaceAt(vec3 n) {
      float cr = cos(${LEAN[0]}), sr = sin(${LEAN[0]}), ct = cos(${LEAN[1]}), st = sin(${LEAN[1]});
      vec3 s = vec3(cr * n.x - sr * n.y, sr * n.x + cr * n.y, n.z);
      s = vec3(s.x, ct * s.y + st * s.z, ct * s.z - st * s.y);
      float north = asin(clamp(s.y, -1., 1.));
      float wind = (.55 * sin(north * 21.) + .45 * sin(north * 9. + 1.)) * .10 * sin(age / 45.);
      vec2 at = vec2((atan(s.x, s.z) + spin + wind) / 6.2831853, (1.5707963 - north) / (1.5707963 - (${SOUTH})));
      // Restore fine cloud contrast from the adjacent mip without sharpening the limb.
      float level = max(0., lod + .65 * log2(1. / max(n.z, .08)));
      vec3 fine = textureLod(surface, at, level).rgb;
      vec3 broad = textureLod(surface, at, level + 1.).rgb;
      return clamp(fine + .32 * smoothstep(.08, .45, n.z) * (fine - broad), 0., 1.);
    }
    void main() {
      vec2 p = vec2(gl_FragCoord.x, view.y * scale - gl_FragCoord.y) / scale;
      vec2 q = mat2(axis.x, -axis.y, axis.y, axis.x) * (p - middle);
      vec3 c = ground + cloudsAt(q, drift.x, 0.) + cloudsAt(q + vec2(0, 90. * unit), drift.y, .5);
      if (trailLight > 0.) {
        vec2 way = trail.zw - trail.xy;
        float along = clamp(dot(p - trail.xy, way) / dot(way, way), 0., 1.);
        float off = length(p - trail.xy - way * along);
        c += vec3(.86, .91, 1.) * trailLight * along * along * exp(-off * off * 1.4);
      }
      if (ship.w > 0.) {
        vec2 off = p - ship.xy, ahead = vec2(cos(ship.z), sin(ship.z));
        float behind = dot(off, ahead), beside = dot(off, vec2(-ahead.y, ahead.x));
        c += ship.w * (vec3(.80, .88, 1.) * exp(-dot(off, off) * .9) + step(behind, 0.) * vec3(.25, .42, .75) * .5 * exp(min(behind, 0.) * .11 - beside * beside * 1.6));
      }
      vec2 d = (p - ball.xy) / ball.z * vec2(1, -1);
      float far = length(d), soft = 1.2 / (ball.z * scale);
      vec4 other = vec4(0);
      vec2 m = (p - moon.xy) / moon.z / 2.08 + .5;
      if (all(greaterThan(m, vec2(0))) && all(lessThan(m, vec2(1)))) other = textureLod(face, m, log2(float(textureSize(face, 0).x) / (moon.z * 2.08 * scale)));
      if (moon.w < 0.) c = mix(c, other.rgb, other.a);
      if (far < 1.09) {
        vec3 air = vec3(.60, .68, .95);
        // How much sun the edge gets that is nearest to this point.
        float day = smoothstep(-.35, .55, dot(vec3(d / max(far, .001), 0), light));
        if (far > 1. - soft) c += air * ((.05 + .50 * day) * exp(-(far - 1.) * 170.) + .13 * day * exp(-(far - 1.) * 45.)) * (1. - smoothstep(1.04, 1.09, far));
        if (far < 1. + soft) {
          vec3 n = vec3(d, sqrt(max(0., 1. - min(1., far * far))));
          float sun = dot(n, light);
          float lit = pow(clamp(sun * 1.15 + .05, 0., 1.), .7) * smoothstep(-.08, .16, sun);
          // The moon throws its shadow on the clouds.
          vec3 to = vec3((moon.xy - ball.xy) / ball.z * vec2(1, -1), moon.w) - n;
          float toward = dot(to, light);
          if (toward > 0.) lit *= 1. - .72 * (1. - smoothstep(.83, 1.07, length(to - light * toward) * ball.z / moon.z));
          float edge = 1. - n.z;
          vec3 body = surfaceAt(n) * 1.15 * lit * mix(.62, 1., sqrt(n.z)) * mix(vec3(1.08, .84, .72), vec3(1), smoothstep(.0, .4, sun));
          body += air * (pow(edge, 3.) * .55 * smoothstep(-.15, .5, sun) + .09 * pow(edge, 7.)) + vec3(.010, .011, .019);
          c = mix(c, body, 1. - smoothstep(1. - soft, 1. + soft, far));
        }
      }
      if (!(moon.w < 0.)) c = mix(c, other.rgb, other.a);
      color = vec4(c + dither(gl_FragCoord.xy) / 255., 1);
    }`;

  const STARS = `#version 300 es
    precision highp float;
    in vec4 spot;
    in vec3 tint;
    uniform vec2 view;
    uniform float scale;
    out vec3 glow;
    out float wide, core;
    void main() {
      // spot: place, size, brightness.
      core = spot.z;
      wide = (spot.z * 4. + 14. * smoothstep(1.1, 2.2, spot.z)) * scale + 2.;
      gl_PointSize = wide;
      glow = tint * spot.w;
      gl_Position = vec4(spot.xy / view * vec2(2, -2) + vec2(-1, 1), 0, 1);
    }`;

  const STAR = `#version 300 es
    precision highp float;
    in vec3 glow;
    in float wide, core;
    uniform float scale;
    out vec4 color;
    void main() {
      float far = length((gl_PointCoord - .5) * wide / scale) / core;
      // The middle of a bright star is white, its glow has the colour.
      vec3 heart = mix(glow, vec3(max(glow.r, max(glow.g, glow.b))), smoothstep(1.0, 2.2, core) * .7);
      color = vec4(heart * exp(-far * far * 1.3) + glow * (.16 * exp(-far * 1.25)) * (1. - smoothstep(wide * .3 / scale, wide * .5 / scale, far * core)), 0);
    }`;

  function drawFine(canvas, pictures, weak) {
    const gl = canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, stencil: false, powerPreference: 'low-power', failIfMajorPerformanceCaveat: true });
    if (!gl) return null;
    const program = (vertex, fragment) => {
      const made = gl.createProgram();
      for (const [type, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
        const part = gl.createShader(type);
        gl.shaderSource(part, text);
        gl.compileShader(part);
        gl.attachShader(made, part);
      }
      // The same place in every program, so that one description of the points fits.
      [['corner', 0], ['spot', 0], ['tint', 1]].forEach(([name, at]) => gl.bindAttribLocation(made, at, name));
      gl.linkProgram(made);
      const places = new Map();
      return {
        made,
        works: () => gl.getProgramParameter(made, gl.LINK_STATUS) || (console.warn(gl.getProgramInfoLog(made)), false),
        at(name) {
          if (!places.has(name)) places.set(name, gl.getUniformLocation(made, name));
          return places.get(name);
        }
      };
    };
    const beside = gl.getExtension('KHR_parallel_shader_compile');
    const scene = program(COVER, SCENE);
    const dots = program(STARS, STAR);
    const cover = gl.createVertexArray();
    gl.bindVertexArray(cover);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    const field = gl.createVertexArray();
    const points = gl.createBuffer();
    gl.bindVertexArray(field);
    gl.bindBuffer(gl.ARRAY_BUFFER, points);
    [[0, 4, 0], [1, 3, 16]].forEach(([at, count, from]) => {
      gl.enableVertexAttribArray(at);
      gl.vertexAttribPointer(at, count, gl.FLOAT, false, 28, from);
    });
    [pictures.surface, pictures.band, pictures.moon].forEach((picture, index) => {
      gl.activeTexture(gl.TEXTURE0 + index);
      gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, picture);
      gl.generateMipmap(gl.TEXTURE_2D);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, index === 0 ? gl.REPEAT : gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    });
    // Supersample standard displays, preserve native phone density and cap GPU memory.
    let sharp = weak ? 2 : 3;
    let scale = 1;
    let list = null;
    let checked = false;
    return {
      every: 1000 / 24,
      /** The browser compiles beside the page: nothing waits for it. */
      ready() {
        if (checked) return true;
        if (beside && ![scene, dots].every(({ made }) => gl.getProgramParameter(made, beside.COMPLETION_STATUS_KHR))) return false;
        if (![scene, dots].every((it) => it.works())) throw new Error('shader');
        checked = true;
        return true;
      },
      size(view) {
        const target = Math.max(weak ? 1 : 1.5, view.density);
        scale = Math.min(sharp, target, Math.sqrt((weak ? 4.2e6 : 12e6) / (view.width * view.height)));
        canvas.width = Math.round(view.width * scale);
        canvas.height = Math.round(view.height * scale);
        scale = canvas.width / view.width;
      },
      coarser() {
        if (scale <= 1) return false;
        sharp = Math.max(1, scale - .25);
        return true;
      },
      draw({ view, stars, time, moon, seen, sway }) {
        const { ball } = view;
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.disable(gl.BLEND);
        gl.bindVertexArray(cover);
        gl.useProgram(scene.made);
        gl.uniform1i(scene.at('surface'), 0);
        gl.uniform1i(scene.at('band'), 1);
        gl.uniform1i(scene.at('face'), 2);
        gl.uniform2f(scene.at('view'), view.width, view.height);
        gl.uniform1f(scene.at('scale'), scale);
        gl.uniform1f(scene.at('unit'), view.unit);
        gl.uniform2fv(scene.at('axis'), view.axis);
        gl.uniform2f(scene.at('middle'), view.middle[0] + sway[0] * .3, view.middle[1] + sway[1] * .3);
        gl.uniform2f(scene.at('drift'), time * DRIFT, time * DRIFT * 2);
        gl.uniform1f(scene.at('spin'), wrap(2.6 + time / DAY * TURN, TURN));
        gl.uniform1f(scene.at('age'), time);
        gl.uniform1f(scene.at('lod'), Math.log2(pictures.surface.naturalWidth / (TURN * ball.r * scale)));
        const [x, y] = [ball.x + sway[0] * .5, ball.y + sway[1] * .5];
        gl.uniform3f(scene.at('ball'), x, y, ball.r);
        gl.uniform3fv(scene.at('light'), LIGHT);
        gl.uniform3fv(scene.at('ground'), GROUND.map((part) => part / 255));
        gl.uniform4f(scene.at('moon'), x + moon[0] * ball.r + sway[0] * .2, y - moon[1] * ball.r + sway[1] * .2, ball.r * MOON_RADIUS, moon[2]);
        gl.uniform1f(scene.at('trailLight'), seen.trail?.light ?? 0);
        if (seen.trail) gl.uniform4f(scene.at('trail'), ...seen.trail.from, ...seen.trail.to);
        gl.uniform4f(scene.at('ship'), ...(seen.ship ? [...seen.ship.at, seen.ship.angle, seen.ship.light] : [0, 0, 0, 0]));
        gl.drawArrays(gl.TRIANGLES, 0, 3);

        list = list?.length === stars.length * 7 ? list : new Float32Array(stars.length * 7);
        const moonPlace = [x + moon[0] * ball.r, y - moon[1] * ball.r];
        let count = 0;
        for (const star of stars) {
          const [left, top] = starAt(star, view, time);
          const place = [left + sway[0] * star.speed / 20, top + sway[1] * star.speed / 20];
          if (place[0] < -9 || place[1] < -9 || place[0] > view.width + 9 || place[1] > view.height + 9) continue;
          if (Math.hypot(place[0] - x, place[1] - y) < ball.r || Math.hypot(place[0] - moonPlace[0], place[1] - moonPlace[1]) < ball.r * MOON_RADIUS) continue;
          const light = star.bright * shimmer(star, time) * aboveLinks(place[1]);
          list.set([...place, star.size, light, ...COLOURS[star.colour]], count * 7);
          count += 1;
        }
        gl.enable(gl.BLEND);
        gl.blendFunc(gl.ONE, gl.ONE);
        gl.bindVertexArray(field);
        gl.bindBuffer(gl.ARRAY_BUFFER, points);
        gl.bufferData(gl.ARRAY_BUFFER, list, gl.DYNAMIC_DRAW);
        gl.useProgram(dots.made);
        gl.uniform2f(dots.at('view'), view.width, view.height);
        gl.uniform1f(dots.at('scale'), scale);
        gl.drawArrays(gl.POINTS, 0, count);
      },
      settle() { gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4)); },
      stop() { gl.getExtension('WEBGL_lose_context')?.loseContext(); }
    };
  }
  /** Stars are faint behind the links at the head of the page. */
  const aboveLinks = (top) => .22 + .78 * smooth(56, 110, top);

  // --- Without a graphics card -------------------------------------------------

  const page = (width, height, wish) => {
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(width));
    canvas.height = Math.max(1, Math.round(height));
    return [canvas, canvas.getContext('2d', wish)];
  };

  /**
   * Everything far away is painted once and moved by whole points. The planet
   * is looked up: for each of its points stands where it is in the surface
   * picture, and turning is only a shift in there.
   */
  function drawLight(canvas, pictures, weak) {
    const context = canvas.getContext('2d', { alpha: false });
    if (!context) return null;
    const WIDE = 2048;
    const ROWS = 711;
    const [sheet, sheetContext] = page(WIDE, ROWS, { willReadFrequently: true });
    sheetContext.drawImage(pictures.surface, 0, 0, WIDE, ROWS);
    const colours = new Uint32Array(sheetContext.getImageData(0, 0, WIDE, ROWS).data.buffer);
    sheet.width = 1;
    const shifts = new Int32Array(ROWS);

    const sprites = COLOURS.map((colour) => [.6, .8, 1, 1.4, 1.9, 2.5].map((size) => {
      const reach = size > 1.1 ? size * 5 : size * 2.4;
      const [sprite, paint] = page(Math.ceil(reach) * 2 + 1, Math.ceil(reach) * 2 + 1);
      const middle = sprite.width / 2;
      const light = paint.createRadialGradient(middle, middle, 0, middle, middle, reach);
      const tone = (pale, strength) => `rgb(${colour.map((part) => Math.round(255 * (part + (1 - part) * pale))).join(' ')} / ${strength})`;
      for (let step = 0; step <= 12; step += 1) {
        const far = (step / 12) ** 1.5 * reach / size;
        const heart = Math.exp(-far * far * 1.3);
        light.addColorStop((step / 12) ** 1.5, tone(size > 1.1 ? heart * .7 : 0, step === 12 ? 0 : Math.min(1, heart + .16 * Math.exp(-far * 1.25))));
      }
      paint.fillStyle = light;
      paint.fillRect(0, 0, sprite.width, sprite.height);
      return { sprite, size, middle };
    }));
    const spriteOf = (star) => sprites[star.colour].reduce((best, next) => Math.abs(next.size - star.size) < Math.abs(best.size - star.size) ? next : best);

    let view = null;
    let lamps = [];
    let globe = null;
    let companion = null;
    let shrink = 1;
    let far = [];
    let back = null;

    /** The far sky, a little larger than the window, as it is at `time`. */
    function paintBack(time) {
      const { width, height, unit, axis, across, middle, long } = view;
      const spare = DRIFT * 40;
      const [aside, top] = [Math.ceil(axis[0] * spare), Math.ceil(-axis[1] * spare)];
      const [target, paint] = back?.parts ?? page(width + aside + 1, height + top + 1, { alpha: false });
      paint.setTransform(1, 0, 0, 1, 0, 0);
      paint.globalCompositeOperation = 'source-over';
      paint.fillStyle = `rgb(${GROUND.join(' ')})`;
      paint.fillRect(0, 0, target.width, target.height);
      paint.globalCompositeOperation = 'lighter';
      const part = 1536 * unit;
      const begin = -(DRIFT * time + .52 * part);
      for (const [row, beside] of [[0, 0], [512, -90]]) {
        paint.setTransform(axis[0], axis[1], across[0], across[1], middle[0], middle[1] + top);
        for (let tile = Math.floor((-long * 1.2 - begin) / part); begin + tile * part < long * 1.2; tile += 1) {
          paint.save();
          // The picture is laid end to end, every other time turned round.
          paint.translate(begin + tile * part + (tile % 2 ? part : 0), 0);
          if (tile % 2) paint.scale(-1, 1);
          paint.drawImage(pictures.band, 0, row + 3, 1536, 506, 0, (beside - 253) * unit, part, 506 * unit);
          paint.restore();
        }
      }
      paint.setTransform(1, 0, 0, 1, 0, top);
      for (const star of far) {
        const [x, y] = starAt(star, view, time);
        // Those that come in while this sheet is used are there already.
        for (const round of [0, long]) {
          const [left, high] = [x + axis[0] * round, y + axis[1] * round];
          if (left > width + aside + 9 || high < -top - 9 || left < -9 || high > height + 9) continue;
          paint.globalAlpha = Math.min(1, star.bright * 1.1);
          paint.drawImage(star.sprite, left - star.middle, high - star.middle);
        }
      }
      paint.globalAlpha = 1;
      back = { parts: [target, paint], time, top };
    }
    function drawBack(time) {
      if (!back || time < back.time || time - back.time > 39) paintBack(time);
      const moved = (time - back.time) * DRIFT;
      context.drawImage(back.parts[0], Math.round(view.axis[0] * moved), Math.round(back.top + view.axis[1] * moved), view.width, view.height, 0, 0, view.width, view.height);
    }

    /** Where each point of the planet is in the surface picture, and its light. */
    function shapeGlobe() {
      const { ball, width, height } = view;
      const left = Math.max(0, Math.floor(ball.x - ball.r * 1.09));
      const top = Math.max(0, Math.floor(ball.y - ball.r * 1.09));
      const wide = Math.min(width, Math.ceil(ball.x + ball.r * 1.09)) - left;
      const high = Math.min(height, Math.ceil(ball.y + ball.r * 1.09)) - top;
      const [veil, veilPaint] = page(wide, high);
      const [face, facePaint] = page(wide, high);
      const light = veilPaint.createImageData(wide, high);
      const [cr, sr, ct, st] = [Math.cos(LEAN[0]), Math.sin(LEAN[0]), Math.cos(LEAN[1]), Math.sin(LEAN[1])];
      const air = light.data;
      for (let row = 0; row < high; row += 1) {
        for (let column = 0; column < wide; column += 1) {
          const x = (left + column + .5 - ball.x) / ball.r;
          const y = -(top + row + .5 - ball.y) / ball.r;
          const off = Math.hypot(x, y);
          if (off >= 1.09) continue;
          const at = row * wide + column;
          const cover = Math.max(0, Math.min(1, (1 - off) * ball.r + .5));
          const day = smooth(-.35, .55, (x * LIGHT[0] + y * LIGHT[1]) / off);
          const glow = ((.05 + .5 * day) * Math.exp(-(off - 1) * 170) + .13 * day * Math.exp(-(off - 1) * 45)) * smooth(1.09, 1.04, off);
          const z = Math.sqrt(Math.max(0, 1 - off * off));
          const sun = x * LIGHT[0] + y * LIGHT[1] + z * LIGHT[2];
          const shine = Math.min(1, 1.15 * Math.max(0, Math.min(1, sun * 1.15 + .05)) ** .7 * smooth(-.08, .16, sun) * (.62 + .38 * Math.sqrt(z)));
          const haze = (1 - z) ** 3 * .55 * smooth(-.15, .5, sun) + .09 * (1 - z) ** 7;
          const dusk = shine * (1 - smooth(0, .4, sun));
          const blue = cover * haze + (1 - cover) * glow;
          const [red, green, violet] = [153 * blue + cover * (2.5 + 10 * dusk), 173 * blue + cover * 2.8, 242 * blue + cover * 4.8];
          // Drawn over the surface: what covers it is the night, what it adds is the air.
          const alpha = Math.max(cover * (1 - shine), red / 255, violet / 255, 1 / 255);
          air[at * 4] = red / alpha;
          air[at * 4 + 1] = green / alpha;
          air[at * 4 + 2] = violet / alpha;
          air[at * 4 + 3] = alpha * 255;
        }
      }
      veilPaint.putImageData(light, 0, 0);
      const [columns, rows] = [wide, high];
      const [ground, groundPaint] = page(columns, rows);
      const picture = groundPaint.createImageData(columns, rows);
      const from = new Int32Array(columns * rows);
      const spans = [];
      const edges = [];
      for (let row = 0; row < rows; row += 1) {
        let first = -1;
        let last = -1;
        for (let column = 0; column < columns; column += 1) {
          const x = (left + column + .5 - ball.x) / ball.r;
          const y = -(top + row + .5 - ball.y) / ball.r;
          const off = Math.hypot(x, y);
          const inside = Math.min(1, (1 - off) * ball.r + .5);
          if (off >= 1 || inside <= 0) continue;
          const z = Math.sqrt(Math.max(0, 1 - x * x - y * y));
          if (x * LIGHT[0] + y * LIGHT[1] + z * LIGHT[2] < -.07) continue;
          const [a, b] = [cr * x - sr * y, sr * x + cr * y];
          const north = Math.asin(Math.max(-1, Math.min(1, ct * b + st * z)));
          const line = Math.max(0, Math.min(ROWS - 1, Math.round((Math.PI / 2 - north) / (Math.PI / 2 - SOUTH) * ROWS)));
          from[row * columns + column] = line * WIDE + wrap(Math.round(Math.atan2(a, ct * z - st * b) / TURN * WIDE), WIDE);
          if (inside < 1) edges.push((row * columns + column) * 4 + 3, Math.round(inside * 255));
          if (first < 0) first = column;
          last = column;
        }
        if (first >= 0) spans.push([row * columns + first, row * columns + last]);
      }
      const points = new Uint32Array(picture.data.buffer);
      globe = { left, top, ground, groundPaint, veil, face, facePaint, picture, points, turned: null, from, spans, edges };
    }
    function turnGlobe(time) {
      const { points, from, spans, edges, picture, ground, groundPaint, veil, face, facePaint } = globe;
      const spin = 2.6 + time / DAY * TURN;
      // Update with the texture instead of waiting for a two-pixel jump.
      const turned = Math.floor(spin * WIDE * 16 / TURN);
      if (globe.turned === turned) return;
      globe.turned = turned;
      for (let line = 0; line < ROWS; line += 1) {
        const north = Math.PI / 2 - line / ROWS * (Math.PI / 2 - SOUTH);
        shifts[line] = Math.round(wrap(spin + windAt(north, time), TURN) / TURN * WIDE * 256);
      }
      for (const [begin, end] of spans) {
        for (let at = begin; at <= end; at += 1) {
          const place = from[at];
          // Blend adjacent longitudes so slow rotation never jumps a whole texel.
          // Each opaque pixel holds red and blue in separate 16-bit lanes.
          const row = place & ~2047;
          const shift = shifts[place >> 11];
          const x = place + (shift >> 8);
          const weight = shift & 255;
          const a = colours[row | (x & 2047)];
          const b = colours[row | ((x + 1) & 2047)];
          const rb = (a & 0xff00ff) * (256 - weight) + (b & 0xff00ff) * weight;
          const g = (a & 0xff00) * (256 - weight) + (b & 0xff00) * weight;
          points[at] = 0xff000000 | ((rb >>> 8) & 0xff00ff) | ((g >>> 8) & 0xff00);
        }
      }
      // Soft along the edge.
      for (let index = 0; index < edges.length; index += 2) picture.data[edges[index]] = edges[index + 1];
      groundPaint.putImageData(picture, 0, 0);
      facePaint.clearRect(0, 0, face.width, face.height);
      facePaint.drawImage(ground, 0, 0);
      facePaint.drawImage(veil, 0, 0);
    }
    function drawShadow(moon) {
      // Along the light from the moon to the clouds.
      const toward = moon[0] * LIGHT[0] + moon[1] * LIGHT[1] + moon[2] * LIGHT[2];
      const root = toward * toward - (moon[0] ** 2 + moon[1] ** 2 + moon[2] ** 2 - 1);
      if (root <= 0 || toward <= 0) return;
      const long = toward - Math.sqrt(root);
      const [x, y, z] = moon.map((part, index) => part - LIGHT[index] * long);
      // Low light draws it out along the ground.
      const sun = x * LIGHT[0] + y * LIGHT[1] + z * LIGHT[2];
      if (z < .1 || sun < .06) return;
      const slant = LIGHT.map((part, index) => part - [x, y, z][index] * sun);
      const even = Math.hypot(...slant);
      const [a, b, c] = slant.map((part) => part / even);
      const { ball } = view;
      const reach = ball.r * MOON_RADIUS * 1.07;
      context.save();
      context.beginPath();
      context.arc(ball.x, ball.y, ball.r, 0, TURN);
      context.clip();
      context.transform(a / sun, -b / sun, y * c - z * b, x * c - z * a, ball.x + x * ball.r, ball.y - y * ball.r);
      const dark = context.createRadialGradient(0, 0, reach * .77, 0, 0, reach);
      dark.addColorStop(0, 'rgb(8 8 15 / .72)');
      dark.addColorStop(.5, 'rgb(8 8 15 / .4)');
      dark.addColorStop(1, 'rgb(8 8 15 / 0)');
      context.fillStyle = dark;
      context.fillRect(-reach, -reach, reach * 2, reach * 2);
      context.restore();
    }
    return {
      every: 116,
      ready: () => true,
      coarser() { this.every = Math.min(250, this.every * 1.5); return true; },
      size(next, stars) {
        // Keep full HD at native resolution and resolve high-density phone screens.
        shrink = Math.min(next.density, weak ? 2 : 3, Math.sqrt((weak ? 2.6e6 : 4.2e6) / (next.width * next.height)));
        const small = (value) => value * shrink;
        view = {
          ...next, width: Math.round(small(next.width)), height: Math.round(small(next.height)), unit: small(next.unit), long: small(next.long), wide: small(next.wide), beside: small(next.beside),
          middle: next.middle.map(small), ball: { x: small(next.ball.x), y: small(next.ball.y), r: small(next.ball.r) }
        };
        canvas.width = view.width;
        canvas.height = view.height;
        const dressed = stars.map((star) => ({ ...star, ...spriteOf(star) }));
        // The near and bright ones go their own ways and shimmer. All others stay together.
        const order = dressed.sort((one, two) => two.speed * two.bright - one.speed * one.bright);
        const alone = Math.min(75, Math.round(view.width * view.height / 14000));
        lamps = order.slice(0, alone);
        far = order.slice(alone).map((star) => ({ ...star, speed: DRIFT }));
        back = null;
        shapeGlobe();
        const wide = Math.round(view.ball.r * MOON_RADIUS * 2.08);
        const [sheetOfMoon, paint] = page(wide, wide);
        paint.imageSmoothingQuality = 'high';
        paint.drawImage(pictures.moon, 0, 0, wide, wide);
        companion = sheetOfMoon;
      },
      draw({ time, moon, seen }) {
        context.globalCompositeOperation = 'source-over';
        drawBack(time);
        context.globalCompositeOperation = 'lighter';
        const { ball } = view;
        for (const star of lamps) {
          const [x, y] = starAt(star, view, time);
          if (x < -9 || y < -9 || x > view.width + 9 || y > view.height + 9 || Math.hypot(x - ball.x, y - ball.y) < ball.r - 3) continue;
          context.globalAlpha = Math.max(0, Math.min(1, star.bright * shimmer(star, time) * aboveLinks(y) * 1.1));
          context.drawImage(star.sprite, x - star.middle, y - star.middle);
        }
        if (seen.trail) {
          const { light } = seen.trail;
          const [from, to] = [seen.trail.from, seen.trail.to].map((at) => at.map((part) => part * shrink));
          const line = context.createLinearGradient(...from, ...to);
          line.addColorStop(0, 'rgb(219 232 255 / 0)');
          line.addColorStop(1, 'rgb(219 232 255)');
          context.globalAlpha = light;
          context.strokeStyle = line;
          context.lineWidth = 1.4;
          context.beginPath();
          context.moveTo(...from);
          context.lineTo(...to);
          context.stroke();
        }
        if (seen.ship) {
          const { sprite, middle } = sprites[4][2];
          context.globalAlpha = seen.ship.light;
          context.drawImage(sprite, seen.ship.at[0] * shrink - middle, seen.ship.at[1] * shrink - middle);
        }
        context.globalAlpha = 1;
        context.globalCompositeOperation = 'source-over';
        const drawMoon = () => context.drawImage(companion, ball.x + moon[0] * ball.r - companion.width / 2, ball.y - moon[1] * ball.r - companion.height / 2);
        if (moon[2] < 0) drawMoon();
        turnGlobe(time);
        context.drawImage(globe.face, globe.left, globe.top);
        drawShadow(moon);
        if (moon[2] >= 0) drawMoon();
      },
      settle() { context.getImageData(0, 0, 1, 1); },
      stop() {}
    };
  }

  // --- The moments ---------------------------------------------------------------

  /**
   * Shows the sky on canvases that `place` puts into the page. `begin` tells
   * when the first picture is there, `ended` that nothing can be drawn at all.
   */
  function open({ pictures, weak = false, place, begin = () => {}, ended = () => {} }) {
    const events = makeEvents();
    const pointer = { x: 0, y: 0, atX: 0, atY: 0 };
    let drawer = null;
    let canvas = null;
    let view = null;
    let stars = [];
    let time = 0;
    let last = 0;
    let request = 0;
    let timer = 0;
    let running = false;
    let resting = false;
    let touched = 0;
    let shown = false;
    let late = 0;
    let counted = 0;

    function take(make) {
      const next = document.createElement('canvas');
      drawer = make(next, pictures, weak);
      if (!drawer) return false;
      if (canvas) { watcher.unobserve(canvas); canvas.remove(); }
      canvas = next;
      canvas.addEventListener('webglcontextlost', simpler, { once: true });
      place(canvas);
      watcher.observe(canvas);
      view = null;
      return true;
    }
    /** From the graphics card to the light drawer. After that nothing is left. */
    function simpler() {
      if (!drawer) return;
      const before = drawer;
      const { every } = before;
      if (every < 50 && take(drawLight)) { before.stop(); shown = false; counted = 0; late = 0; return; }
      stop();
      ended();
    }
    function measure() {
      const width = Math.round(canvas.clientWidth);
      const height = Math.round(canvas.clientHeight);
      if (!width || !height) return false;
      const density = window.devicePixelRatio || 1;
      if (view?.width === width && view.height === height && view.density === density) return true;
      view = { ...layout(width, height), density };
      const count = Math.min(4200, Math.round(width * height / 280));
      if (stars.length < count) stars = makeStars(count);
      drawer.size(view, stars);
      return true;
    }
    function draw() {
      pointer.atX += (pointer.x - pointer.atX) * .045;
      pointer.atY += (pointer.y - pointer.atY) * .045;
      // The course is steady, the ship is not quite.
      const sway = [.35 * (Math.sin(time / 33) + pointer.atX), .35 * (Math.sin(time / 47) + pointer.atY)];
      // Slow the whole scene together, independently of frame pacing and idle timeouts.
      const age = time / 56;
      drawer.draw({ view, stars, time: age, moon: moonAt(age, view.narrow), seen: events(age, view), sway });
    }
    /** Draws coarser when the device cannot keep up, then in the light way. */
    function watch(gap, cost) {
      counted += 1;
      if (gap > drawer.every * 1.6 || cost > drawer.every * .4) late += 1;
      if (counted < 45) return;
      const behind = late > 18;
      counted = 0;
      late = 0;
      if (!behind) return;
      if (drawer.coarser()) { if (drawer.every < 50) drawer.size(view, stars); } else simpler();
    }
    function step(now) {
      if (!running) return;
      // Without a graphics card it costs the processor something: not for an empty chair.
      if (drawer.every > 50 && now - touched > REST) { pause(); resting = true; return; }
      try {
        if (!shown) {
          if (drawer.ready() && measure()) {
            draw();
            shown = true;
            last = now;
            begin(canvas);
          }
        } else {
          const gap = now - last;
          // Screens refresh at their own pace: a little early is on time.
          if (gap >= drawer.every - 4) {
            last = now;
            // After a pause of the browser it goes on where it was.
            if (gap < 700) time += gap / 1000;
            if (view.density !== (window.devicePixelRatio || 1) && !measure()) return next();
            const from = performance.now();
            draw();
            if (gap < 700) watch(gap, performance.now() - from);
          }
        }
      } catch (_) { simpler(); }
      next();
    }
    function next() {
      if (!running) return;
      const wait = shown ? drawer.every - (performance.now() - last) - 12 : 0;
      // The page is not woken for frames that are not drawn.
      if (wait > 20) timer = window.setTimeout(() => { request = window.requestAnimationFrame(step); }, wait);
      else request = window.requestAnimationFrame(step);
    }
    function play() {
      if (running) return;
      running = true;
      resting = false;
      last = performance.now();
      touched = last;
      counted = 0;
      late = 0;
      next();
    }
    function pause() {
      running = false;
      resting = false;
      window.clearTimeout(timer);
      window.cancelAnimationFrame(request);
    }
    const INPUTS = ['pointermove', 'pointerdown', 'keydown', 'wheel', 'touchstart', 'scroll', 'focus'];
    /** Somebody is here. */
    const touch = () => {
      touched = performance.now();
      if (resting) play();
    };
    const moved = (event) => {
      if (event.pointerType !== 'mouse') return;
      pointer.x = .5 - event.clientX / window.innerWidth;
      pointer.y = .5 - event.clientY / window.innerHeight;
    };
    const watcher = new ResizeObserver(() => { if (shown && measure()) draw(); });
    window.addEventListener('pointermove', moved, { passive: true });
    INPUTS.forEach((name) => window.addEventListener(name, touch, { passive: true }));
    function stop() {
      pause();
      watcher.disconnect();
      window.removeEventListener('pointermove', moved);
      INPUTS.forEach((name) => window.removeEventListener(name, touch));
      const before = drawer;
      drawer = null;
      before?.stop();
    }
    if (!take(drawFine) && !take(drawLight)) { stop(); return null; }
    return {
      play, pause, stop,
      /** For tests: draws the moment `at`, in seconds, and waits until it is done. */
      show(at) {
        time = at;
        draw();
        drawer.settle();
      }
    };
  }

  window.universusSky = { open };
})();
