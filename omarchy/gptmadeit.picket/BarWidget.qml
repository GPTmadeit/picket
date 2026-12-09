import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// picket in the bar: a radar glyph with the number of military contacts in
// range, and a dropdown scope under it (Panel.qml), the way the clock opens
// its calendar.
//
// The data comes from `picket bar`, a long-running process that follows the
// same feeds as the terminal scope and prints one JSON line every couple of
// seconds. It runs while this widget is in the bar so the count stays live;
// remove the widget and it stops. Your location never leaves picket: the
// lines carry range and bearing from home, not coordinates.
BarWidget {
  id: root
  moduleName: "gptmadeit.picket"


  // Latest `state` and `map` lines from picket; null until the first one.
  property var feedState: null
  property var feedMap: null
  property string feedError: ""
  property bool processDown: false

  readonly property string binary: {
    var b = String(setting("binary", "") || "")
    return b !== "" ? b : Quickshell.env("HOME") + "/.local/bin/picket"
  }
  readonly property bool demo: setting("demo", false) === true

  readonly property int inRange: feedState ? (feedState.in_range || 0) : 0
  readonly property bool alerting: !!feedState && (feedState.emergency === true || (feedState.close || 0) > 0)

  // Parses one line; anything that isn't a small JSON object of a known type
  // is dropped.
  function handleLine(line) {
    var text = String(line)
    if (text.length === 0 || text.length > 2000000) return
    var o
    try { o = JSON.parse(text) } catch (e) { return }
    if (!o || typeof o !== "object") return
    if (o.type === "state") {
      root.feedState = o
      root.feedError = ""
      root.processDown = false
    } else if (o.type === "map") {
      root.feedMap = o
    } else if (o.type === "error") {
      root.feedError = String(o.error || "").slice(0, 300)
    }
  }

  Process {
    id: feedProc
    command: root.demo ? [root.binary, "bar", "--demo"] : [root.binary, "bar"]
    running: true
    stdout: SplitParser { onRead: function(line) { root.handleLine(line) } }
    onExited: function(code) {
      root.processDown = true
      restartTimer.restart()
    }
  }

  // picket stopped (no network at boot, an update replaced the binary): try
  // again in a little while.
  Timer {
    id: restartTimer
    interval: 10000
    onTriggered: if (!feedProc.running) feedProc.running = true
  }

  onBinaryChanged: restartProcess()
  onDemoChanged: restartProcess()

  function restartProcess() {
    root.feedState = null
    root.feedMap = null
    if (feedProc.running) feedProc.running = false
    Qt.callLater(function() { feedProc.running = true })
  }

  function openScope() {
    Quickshell.execDetached(["omarchy-launch-or-focus-tui", root.binary])
  }

  // ---- Dropdown. Same shape contract as the built-in panels:
  //      Bar.findPanelWidget wants open/close/opened on the widget root.
  readonly property bool opened: panelLoader.item ? panelLoader.item.opened === true : false

  function open() { if (panelLoader.item) panelLoader.item.open() }
  function close() { if (panelLoader.item) panelLoader.item.close() }
  function togglePanel() { if (panelLoader.item) panelLoader.item.toggle() }

  readonly property bool popoutSwitchClosing: panelLoader.item ? panelLoader.item.popoutSwitchClosing === true : false
  function closeForPopoutSwitch() { if (panelLoader.item) panelLoader.item.closeForPopoutSwitch() }

  function injectPanel() {
    var target = panelLoader.item
    if (!target) return
    target.bar = root.bar
    target.settings = root.settings
    target.anchorItem = button
    target.hostWidget = root
  }

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  onBarChanged: injectPanel()
  onSettingsChanged: injectPanel()

  Loader {
    id: panelLoader
    active: true
    source: Qt.resolvedUrl("Panel.qml")
    visible: false
    onLoaded: {
      root.injectPanel()
      Qt.callLater(root.injectPanel)
    }
  }

  ShellIpc {
    target: "gptmadeit.picket"

    function open(): void { root.open() }
    function close(): void { root.close() }
    function show(): void { root.open() }
    function hide(): void { root.close() }
    function toggle(): void { root.togglePanel() }
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    // nf-md-radar
    text: String.fromCodePoint(0xF0437)
    labelText: root.vertical || root.inRange === 0 ? "" : String(root.inRange)
    active: root.alerting
    slotSize: Style.bar.statusSlot
    tooltipText: ""

    onPressed: function(b) {
      if (b === Qt.MiddleButton || b === Qt.RightButton) root.openScope()
      else root.togglePanel()
    }
  }
}
