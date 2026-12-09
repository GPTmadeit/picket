import QtQuick
import qs.Commons
import qs.Commons as Commons

// The round scope: map outlines and range rings on one canvas that redraws
// only when the map or size changes, blips and the sweep on another that
// redraws a few times a second while the dropdown is open. Blips glow as the
// sweep paints them and fade until it comes round again, like the terminal
// scope. Everything is drawn with Canvas text and paths, so no feed data is
// ever read as markup.
Item {
  id: root

  property var mapData: null
  property var contacts: []
  property real rangeNm: 150
  property real alertNm: 25
  property string selectedHex: ""
  property bool running: false
  property string fontFamily: Style.font.family

  property color ink: Commons.Color.foreground
  property color accent: Commons.Color.accent
  property color urgent: Commons.Color.urgent

  signal picked(string hex)

  // Degrees, clockwise from north.
  property real sweep: 0
  readonly property bool animate: Style.duration(1000) > 0
  readonly property real sweepPeriod: 4.0

  readonly property real radius: Math.min(width, height) / 2 - 2
  readonly property real cx: width / 2
  readonly property real cy: height / 2

  function pos(c) {
    var r = Math.min(1, c.range_nm / Math.max(1, rangeNm)) * radius
    var b = c.bearing * Math.PI / 180
    return { x: cx + r * Math.sin(b), y: cy - r * Math.cos(b) }
  }

  function colorFor(c) {
    if (c.emergency) return root.urgent
    if (c.notable || c.watched) return Qt.tint(root.accent, Qt.rgba(1, 0.75, 0.2, 0.45))
    if (c.sea) return Qt.tint(root.accent, Qt.rgba(0.35, 0.7, 1, 0.5))
    return root.accent
  }

  function niceStep(range) {
    var raw = range / 4
    var mag = Math.pow(10, Math.floor(Math.log(raw) / Math.LN10))
    var n = raw / mag
    var nice = n < 1.5 ? 1 : (n < 3.5 ? 2.5 : (n < 7.5 ? 5 : 10))
    return nice * mag
  }

  onMapDataChanged: mapCanvas.requestPaint()
  onRangeNmChanged: mapCanvas.requestPaint()
  onWidthChanged: mapCanvas.requestPaint()
  onHeightChanged: mapCanvas.requestPaint()
  onInkChanged: mapCanvas.requestPaint()
  onContactsChanged: blipCanvas.requestPaint()
  onSelectedHexChanged: blipCanvas.requestPaint()

  Timer {
    interval: 66
    repeat: true
    running: root.running && root.animate && root.visible
    onTriggered: {
      root.sweep = (root.sweep + 360 * interval / 1000 / root.sweepPeriod) % 360
      blipCanvas.requestPaint()
    }
  }

  // ---- Static layer: scope face, map, rings, bearing ticks.
  Canvas {
    id: mapCanvas
    anchors.fill: parent
    renderStrategy: Canvas.Cooperative

    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      var R = root.radius, cx = root.cx, cy = root.cy
      var ink = root.ink

      // Face.
      var face = ctx.createRadialGradient(cx, cy, 0, cx, cy, R)
      face.addColorStop(0, Qt.rgba(root.accent.r, root.accent.g, root.accent.b, 0.10))
      face.addColorStop(1, Qt.rgba(0, 0, 0, 0.35))
      ctx.fillStyle = face
      ctx.beginPath(); ctx.arc(cx, cy, R, 0, Math.PI * 2); ctx.fill()

      ctx.save()
      ctx.beginPath(); ctx.arc(cx, cy, R, 0, Math.PI * 2); ctx.clip()

      function strokeLayer(lines, color, width, dash) {
        if (!lines) return
        ctx.strokeStyle = color
        ctx.lineWidth = width
        ctx.setLineDash(dash)
        ctx.beginPath()
        for (var i = 0; i < lines.length; i++) {
          var l = lines[i]
          if (!l || l.length < 4) continue
          ctx.moveTo(cx + l[0] * R, cy - l[1] * R)
          for (var j = 2; j + 1 < l.length; j += 2) ctx.lineTo(cx + l[j] * R, cy - l[j + 1] * R)
        }
        ctx.stroke()
      }

      var m = root.mapData && root.mapData.lines ? root.mapData.lines : null
      if (m) {
        strokeLayer(m.state, Qt.rgba(ink.r, ink.g, ink.b, 0.18), 1, [3, 3])
        strokeLayer(m.border, Qt.rgba(ink.r, ink.g, ink.b, 0.35), 1, [])
        strokeLayer(m.lake, Qt.rgba(root.accent.r, root.accent.g, root.accent.b, 0.30), 1, [])
        strokeLayer(m.coast, Qt.rgba(root.accent.r, root.accent.g, root.accent.b, 0.55), 1.2, [])
      }
      ctx.setLineDash([])

      // Range rings.
      var step = root.niceStep(root.rangeNm)
      ctx.strokeStyle = Qt.rgba(ink.r, ink.g, ink.b, 0.14)
      ctx.lineWidth = 1
      ctx.font = Math.round(Style.font.caption * 0.9) + "px '" + root.fontFamily + "'"
      ctx.fillStyle = Qt.rgba(ink.r, ink.g, ink.b, 0.35)
      for (var d = step; d < root.rangeNm * 0.999; d += step) {
        var rr = d / root.rangeNm * R
        ctx.beginPath(); ctx.arc(cx, cy, rr, 0, Math.PI * 2); ctx.stroke()
        ctx.fillText(String(Math.round(d)), cx + 3, cy - rr - 2)
      }
      // Alert radius, dashed.
      if (root.alertNm > 0 && root.alertNm < root.rangeNm) {
        ctx.setLineDash([2, 4])
        ctx.strokeStyle = Qt.rgba(root.urgent.r, root.urgent.g, root.urgent.b, 0.35)
        ctx.beginPath(); ctx.arc(cx, cy, root.alertNm / root.rangeNm * R, 0, Math.PI * 2); ctx.stroke()
        ctx.setLineDash([])
      }
      // Crosshair.
      ctx.strokeStyle = Qt.rgba(ink.r, ink.g, ink.b, 0.08)
      ctx.beginPath(); ctx.moveTo(cx - R, cy); ctx.lineTo(cx + R, cy); ctx.moveTo(cx, cy - R); ctx.lineTo(cx, cy + R); ctx.stroke()

      // Places.
      var places = root.mapData && root.mapData.places ? root.mapData.places : []
      ctx.font = Math.round(Style.font.caption * 0.85) + "px '" + root.fontFamily + "'"
      // Most important first; a label that would overlap one already drawn
      // is left out.
      var taken = []
      for (var p = 0; p < places.length && taken.length < 12; p++) {
        var pl = places[p]
        var px = cx + pl.x * R, py = cy - pl.y * R
        var name = String(pl.name).slice(0, 18)
        var box = { x: px - 3, y: py - 9, w: ctx.measureText(name).width + 9, h: 13 }
        var clash = false
        for (var q = 0; q < taken.length; q++) {
          var o = taken[q]
          if (box.x < o.x + o.w && o.x < box.x + box.w && box.y < o.y + o.h && o.y < box.y + box.h) { clash = true; break }
        }
        if (clash) continue
        taken.push(box)
        ctx.fillStyle = Qt.rgba(ink.r, ink.g, ink.b, pl.kind === "base" ? 0.45 : 0.30)
        if (pl.kind === "base") ctx.fillRect(px - 1.5, py - 1.5, 3, 3)
        else { ctx.beginPath(); ctx.arc(px, py, 1.3, 0, Math.PI * 2); ctx.fill() }
        ctx.fillText(name, px + 4, py + 3)
      }
      ctx.restore()

      // Bezel and bearing ticks.
      ctx.strokeStyle = Qt.rgba(root.accent.r, root.accent.g, root.accent.b, 0.6)
      ctx.lineWidth = 1.5
      ctx.beginPath(); ctx.arc(cx, cy, R, 0, Math.PI * 2); ctx.stroke()
      ctx.lineWidth = 1
      for (var deg = 0; deg < 360; deg += 10) {
        var len = deg % 30 === 0 ? 7 : 3
        var a = deg * Math.PI / 180
        ctx.beginPath()
        ctx.moveTo(cx + Math.sin(a) * R, cy - Math.cos(a) * R)
        ctx.lineTo(cx + Math.sin(a) * (R - len), cy - Math.cos(a) * (R - len))
        ctx.stroke()
      }
      ctx.fillStyle = Qt.rgba(ink.r, ink.g, ink.b, 0.55)
      ctx.font = "bold " + Style.font.caption + "px '" + root.fontFamily + "'"
      ctx.textAlign = "center"
      ctx.fillText("N", cx, cy - R + 18)
      ctx.textAlign = "start"
      // Home.
      ctx.fillStyle = ink
      ctx.beginPath(); ctx.arc(cx, cy, 2, 0, Math.PI * 2); ctx.fill()
    }
  }

  // ---- Live layer: sweep and blips.
  Canvas {
    id: blipCanvas
    anchors.fill: parent
    renderStrategy: Canvas.Cooperative

    onPaint: {
      var ctx = getContext("2d")
      ctx.reset()
      var R = root.radius, cx = root.cx, cy = root.cy
      var live = root.running && root.animate
      var sweepRad = (root.sweep - 90) * Math.PI / 180

      if (live) {
        // Afterglow wedge trailing the beam.
        var wedge = 70 * Math.PI / 180
        var steps = 14
        for (var s = 0; s < steps; s++) {
          var a1 = sweepRad - wedge * (s + 1) / steps
          var a0 = sweepRad - wedge * s / steps
          ctx.fillStyle = Qt.rgba(root.accent.r, root.accent.g, root.accent.b, 0.16 * (1 - s / steps))
          ctx.beginPath(); ctx.moveTo(cx, cy); ctx.arc(cx, cy, R, a1, a0, false); ctx.closePath(); ctx.fill()
        }
        ctx.strokeStyle = Qt.rgba(root.accent.r, root.accent.g, root.accent.b, 0.85)
        ctx.lineWidth = 1.5
        ctx.beginPath(); ctx.moveTo(cx, cy); ctx.lineTo(cx + Math.cos(sweepRad) * R, cy + Math.sin(sweepRad) * R); ctx.stroke()
      }

      var list = root.contacts || []
      ctx.font = "bold " + Style.font.caption + "px '" + root.fontFamily + "'"
      for (var i = list.length - 1; i >= 0; i--) {
        var c = list[i]
        var p = root.pos(c)
        // How long ago the beam passed this bearing, 0..1 of a turn.
        var since = live ? (((root.sweep - c.bearing) % 360) + 360) % 360 / 360 : 0
        var glow = live ? Math.max(0.35, 1 - since * 0.9) : 1
        var col = root.colorFor(c)
        var sel = c.hex === root.selectedHex

        // Velocity leader: where it'll be in two minutes.
        if (c.track !== null && c.track !== undefined && c.gs_kt) {
          var lead = Math.min(R * 0.25, (c.gs_kt / 30) / Math.max(1, root.rangeNm) * R)
          var tr = c.track * Math.PI / 180
          ctx.strokeStyle = Qt.rgba(col.r, col.g, col.b, 0.5 * glow)
          ctx.lineWidth = 1
          ctx.beginPath(); ctx.moveTo(p.x, p.y); ctx.lineTo(p.x + Math.sin(tr) * lead, p.y - Math.cos(tr) * lead); ctx.stroke()
        }

        // Bloom.
        var g = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, 9)
        g.addColorStop(0, Qt.rgba(col.r, col.g, col.b, 0.45 * glow))
        g.addColorStop(1, Qt.rgba(col.r, col.g, col.b, 0))
        ctx.fillStyle = g
        ctx.beginPath(); ctx.arc(p.x, p.y, 9, 0, Math.PI * 2); ctx.fill()

        ctx.fillStyle = Qt.rgba(col.r, col.g, col.b, glow)
        ctx.textAlign = "center"
        ctx.fillText(String(c.symbol || "●"), p.x, p.y + 4)
        ctx.textAlign = "start"

        if (sel) {
          // Lock-on brackets.
          var b = 9, k = 4
          ctx.strokeStyle = root.ink
          ctx.lineWidth = 1.2
          ctx.beginPath()
          ctx.moveTo(p.x - b, p.y - b + k); ctx.lineTo(p.x - b, p.y - b); ctx.lineTo(p.x - b + k, p.y - b)
          ctx.moveTo(p.x + b - k, p.y - b); ctx.lineTo(p.x + b, p.y - b); ctx.lineTo(p.x + b, p.y - b + k)
          ctx.moveTo(p.x - b, p.y + b - k); ctx.lineTo(p.x - b, p.y + b); ctx.lineTo(p.x - b + k, p.y + b)
          ctx.moveTo(p.x + b - k, p.y + b); ctx.lineTo(p.x + b, p.y + b); ctx.lineTo(p.x + b, p.y + b - k)
          ctx.stroke()
          // Dotted bearing line from home.
          ctx.setLineDash([2, 3])
          ctx.strokeStyle = Qt.rgba(root.ink.r, root.ink.g, root.ink.b, 0.4)
          ctx.beginPath(); ctx.moveTo(cx, cy); ctx.lineTo(p.x, p.y); ctx.stroke()
          ctx.setLineDash([])
        }
        // Labels for the selected one and the closest few.
        if (sel || i < 4 || c.emergency || c.notable) {
          ctx.fillStyle = Qt.rgba(root.ink.r, root.ink.g, root.ink.b, sel ? 0.95 : 0.6 * glow + 0.2)
          ctx.fillText(String(c.ident).slice(0, 10), p.x + 8, p.y - 6)
        }
      }
    }
  }

  // Click a blip to pick it.
  MouseArea {
    anchors.fill: parent
    cursorShape: Qt.PointingHandCursor
    onClicked: function(mouse) {
      var best = "", bestD = 14
      var list = root.contacts || []
      for (var i = 0; i < list.length; i++) {
        var p = root.pos(list[i])
        var d = Math.hypot(p.x - mouse.x, p.y - mouse.y)
        if (d < bestD) { bestD = d; best = list[i].hex }
      }
      if (best !== "") root.picked(best)
    }
  }
}
