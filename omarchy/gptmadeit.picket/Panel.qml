import QtQuick
import Quickshell
import qs.Commons
import qs.Commons as Commons
import qs.Ui

// picket's dropdown: the round scope on the left, the picked contact and the
// counts on the right, then the nearest contacts and the latest events.
// BarWidget.qml runs `picket bar` and hands this panel what it reads.
Panel {
  id: root
  moduleName: "gptmadeit.picket"
  ipcTarget: "gptmadeit.picket"
  manageIpc: false

  property var anchorItem: null
  property var hostWidget: null
  readonly property var barIdentity: hostWidget || root

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  readonly property var feedState: hostWidget ? hostWidget.feedState : null
  readonly property var feedMap: hostWidget ? hostWidget.feedMap : null
  readonly property bool feedDown: hostWidget ? (hostWidget.processDown && !feedState) : false
  readonly property string feedError: hostWidget ? hostWidget.feedError : ""
  readonly property var contacts: feedState && feedState.contacts ? feedState.contacts : []
  readonly property var feedEvents: feedState && feedState.events ? feedState.events : []
  readonly property var notableTop: feedState && feedState.top ? feedState.top : []

  // Picked by click or arrow keys; falls back to the nearest.
  property string selectedHex: ""
  readonly property var selected: {
    for (var i = 0; i < contacts.length; i++) if (contacts[i].hex === selectedHex) return contacts[i]
    return contacts.length > 0 ? contacts[0] : null
  }

  readonly property color fg: bar ? bar.foreground : Commons.Color.foreground
  readonly property color dim: Qt.rgba(fg.r, fg.g, fg.b, 0.55)
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family

  function open() {
    root.controller.show()
    Qt.callLater(function() { if (root.opened) setCenterHoverRevealSuppressed(true) })
  }
  function close() {
    setCenterHoverRevealSuppressed(false)
    root.controller.hide()
  }
  function toggle() { if (root.opened) root.close(); else root.open() }
  function switchPanel(direction) {
    if (root.bar && typeof root.bar.switchPanelFrom === "function")
      return root.bar.switchPanelFrom(root.barIdentity, direction)
    return false
  }
  function setCenterHoverRevealSuppressed(value) {
    if (root.bar && typeof root.bar.setCenterHoverRevealSuppressed === "function")
      root.bar.setCenterHoverRevealSuppressed(value)
    else if (root.bar && "centerHoverRevealSuppressed" in root.bar)
      root.bar.centerHoverRevealSuppressed = value
  }

  function stepSelection(dy) {
    if (contacts.length === 0) return
    var at = 0
    for (var i = 0; i < contacts.length; i++) if (contacts[i] === selected) at = i
    at = Math.max(0, Math.min(contacts.length - 1, at + dy))
    root.selectedHex = contacts[at].hex
  }

  function num(v, decimals) { return Commons.I18n.formatNumber(v, decimals || 0) }
  function pad3(v) { var s = String(Math.round(v) % 360); while (s.length < 3) s = "0" + s; return s }
  function clip(s, n) { s = s === null || s === undefined ? "" : String(s); return s.length > n ? s.slice(0, n - 1) + "…" : s }
  function ago(t) {
    var s = Math.max(0, Math.round(Date.now() / 1000 - t))
    if (s < 60) return s + "s"
    if (s < 3600) return Math.round(s / 60) + "m"
    return Math.round(s / 3600) + "h"
  }

  readonly property string statusText: feedDown ? strings.t("status.down")
    : !feedState ? strings.t("status.waiting")
    : feedState.demo ? strings.t("status.demo")
    : feedState.ready ? strings.t("status.live") : strings.t("status.waiting")
  readonly property color statusColor: feedDown ? Commons.Color.urgent
    : (feedState && feedState.ready ? Commons.Color.accent : root.dim)

  component Label: Text {
    textFormat: Text.PlainText
    color: root.fg
    font.family: root.fontFamily
    font.pixelSize: Style.font.body
    elide: Text.ElideRight
  }

  KeyboardPanel {
    id: panel
    anchorItem: root.anchorItem
    owner: root.barIdentity
    bar: root.bar
    open: root.opened
    centerOnBar: false
    focusTarget: panel.loadedContent
    contentWidth: panel.fittedContentWidth(Style.space(860))
    contentHeight: panel.fittedContentHeight(panel.loadedContentHeight)

    content: PanelKeyCatcher {
      id: keyCatcher
      anchors.fill: parent
      implicitHeight: column.implicitHeight
      onMoveRequested: function(dx, dy) { root.stepSelection(dy !== 0 ? dy : dx) }
      onActivateRequested: { root.hostWidget.openScope(); root.close() }
      onCloseRequested: root.close()
      onTabRequested: function(direction) { root.switchPanel(direction) }

      Flickable {
        id: scroll
        anchors.fill: parent
        contentWidth: width
        contentHeight: column.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height

        Column {
          id: column
          width: scroll.width
          spacing: Style.space(12)

          // ---- Header: name, where, range, status.
          Item {
            width: parent.width
            height: Math.max(title.implicitHeight, status.implicitHeight)

            Row {
              id: title
              spacing: Style.space(10)
              Label {
                text: String.fromCodePoint(0xF0437) + "  PICKET"
                font.bold: true
                font.pixelSize: Style.font.title
                font.letterSpacing: 2
              }
              Label {
                anchors.baseline: parent.children[0].baseline
                visible: !!root.feedState
                text: root.feedState ? root.clip(root.feedState.home, 32) + " · " + strings.t("header.range").arg(root.num(root.feedState.range_nm)) : ""
                color: root.dim
                font.pixelSize: Style.font.bodySmall
                width: Math.min(implicitWidth, column.width - status.width - Style.space(180))
              }
            }

            Row {
              id: status
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.space(6)
              Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                width: Style.space(7); height: width; radius: width / 2
                color: root.statusColor
                SequentialAnimation on opacity {
                  running: root.opened && !!root.feedState && root.feedState.ready && Style.duration(1000) > 0
                  loops: Animation.Infinite
                  NumberAnimation { to: 0.3; duration: 900; easing.type: Easing.InOutSine }
                  NumberAnimation { to: 1.0; duration: 900; easing.type: Easing.InOutSine }
                }
              }
              Label {
                text: root.statusText
                color: root.statusColor
                font.pixelSize: Style.font.caption
                font.bold: true
                font.letterSpacing: 1.5
              }
            }
          }

          // ---- Scope and side column.
          Row {
            width: parent.width
            spacing: Style.space(16)

            Radar {
              id: radar
              width: Style.space(480)
              height: width
              mapData: root.feedMap
              contacts: root.contacts
              rangeNm: root.feedState ? root.feedState.range_nm : (root.feedMap ? root.feedMap.range_nm : 150)
              alertNm: root.feedState ? root.feedState.alert_nm : 0
              selectedHex: root.selected ? root.selected.hex : ""
              running: root.opened
              fontFamily: root.fontFamily
              ink: root.fg
              onPicked: function(hex) { root.selectedHex = hex }
            }

            Column {
              width: parent.width - radar.width - parent.spacing
              spacing: Style.space(10)

              // Counts.
              Grid {
                columns: 2
                columnSpacing: Style.space(14)
                rowSpacing: Style.space(4)
                Repeater {
                  model: [
                    { k: "count.inRange", v: root.feedState ? root.feedState.in_range : "–" },
                    { k: "count.world", v: root.feedState ? root.feedState.world_air : "–" },
                    { k: "count.air", v: root.feedState ? root.feedState.air : "–" },
                    { k: "count.sea", v: root.feedState ? root.feedState.sea : "–" }
                  ]
                  Column {
                    required property var modelData
                    Label {
                      text: String(modelData.v)
                      font.pixelSize: Style.font.displayLarge
                      font.bold: true
                    }
                    PanelSectionHeader {
                      text: strings.t(modelData.k)
                      foreground: root.fg
                      fontFamily: root.fontFamily
                    }
                  }
                }
              }

              Label {
                width: parent.width
                visible: !!(root.feedState && root.feedState.ships_yielded)
                text: strings.t("note.shipsYielded")
                color: root.dim
                font.pixelSize: Style.font.caption
                wrapMode: Text.Wrap
                elide: Text.ElideNone
              }

              PanelSeparator { width: parent.width; foreground: root.fg }

              // The picked contact, or why there isn't one.
              Column {
                width: parent.width
                spacing: Style.space(3)
                visible: !!root.selected

                PanelSectionHeader {
                  text: root.selected && root.selected.emergency ? strings.t("emergency") + " · " + root.clip(root.selected.emergency, 16).toUpperCase() : strings.t("section.selected")
                  foreground: root.selected && root.selected.emergency ? Commons.Color.urgent : root.fg
                  fontFamily: root.fontFamily
                }
                Label {
                  width: parent.width
                  text: root.selected ? (root.selected.symbol + " " + root.selected.ident) : ""
                  font.pixelSize: Style.font.heading
                  font.bold: true
                }
                Label {
                  width: parent.width
                  text: root.selected ? root.clip(root.selected.name || root.selected.role_name, 40) : ""
                  color: root.dim
                }
                Label {
                  width: parent.width
                  visible: !!(root.selected && (root.selected.operator || root.selected.country))
                  text: root.selected ? [root.selected.operator, root.selected.country].filter(function(x) { return !!x }).join(" · ") : ""
                  color: root.dim
                  font.pixelSize: Style.font.bodySmall
                }
                Label {
                  width: parent.width
                  text: root.selected ? [
                    strings.t("detail.range").arg(root.num(root.selected.range_nm, 1)).arg(root.pad3(root.selected.bearing)),
                    root.selected.alt,
                    root.selected.gs_kt ? strings.t("detail.speed").arg(root.num(root.selected.gs_kt)) : null
                  ].filter(function(x) { return !!x }).join("  ") : ""
                  font.pixelSize: Style.font.bodySmall
                }
                Label {
                  width: parent.width
                  visible: !!(root.selected && (root.selected.notable || root.selected.doing || root.selected.watched))
                  text: root.selected ? [root.selected.notable, root.selected.doing, root.selected.watched ? "WATCH " + root.selected.watched : null].filter(function(x) { return !!x }).join(" · ") : ""
                  color: Commons.Color.accent
                  font.pixelSize: Style.font.bodySmall
                  font.bold: true
                  wrapMode: Text.Wrap
                  elide: Text.ElideNone
                }
              }

              Label {
                width: parent.width
                visible: !root.selected
                wrapMode: Text.Wrap
                elide: Text.ElideNone
                color: root.dim
                text: root.feedDown ? (root.feedError || strings.t("empty.down"))
                  : root.feedError !== "" ? root.feedError
                  : !root.feedState ? ""
                  : (root.feedState.beyond && root.feedState.beyond.length > 0)
                    ? strings.t("empty.quiet") + "\n" + strings.t("empty.nearest").arg(root.clip(root.feedState.beyond[0].ident, 14)).arg(root.num(root.feedState.beyond[0].range_nm))
                    : strings.t("empty.quiet")
              }

              PanelActionButton {
                iconText: String.fromCodePoint(0xF0379)
                tooltipText: strings.t("action.openScope")
                foreground: root.fg
                fontFamily: root.fontFamily
                bordered: true
                onClicked: { root.hostWidget.openScope(); root.close() }
              }
            }
          }

          // ---- Nearest contacts.
          Column {
            width: parent.width
            spacing: Style.space(2)
            visible: root.contacts.length > 0

            PanelSectionHeader { text: strings.t("section.contacts"); foreground: root.fg; fontFamily: root.fontFamily }

            Repeater {
              model: root.contacts.slice(0, 9)
              Rectangle {
                required property var modelData
                readonly property bool isSel: root.selected && modelData.hex === root.selected.hex
                width: column.width
                height: rowText.implicitHeight + Style.space(6)
                radius: Style.space(4)
                color: isSel ? Qt.rgba(root.fg.r, root.fg.g, root.fg.b, 0.08)
                  : (rowMouse.containsMouse ? Qt.rgba(root.fg.r, root.fg.g, root.fg.b, 0.04) : "transparent")

                Row {
                  id: rowText
                  anchors.verticalCenter: parent.verticalCenter
                  x: Style.space(6)
                  spacing: Style.space(10)
                  Label { width: Style.space(16); text: modelData.symbol; color: modelData.emergency ? Commons.Color.urgent : Commons.Color.accent }
                  Label { width: Style.space(120); text: modelData.ident; font.bold: true }
                  Label { width: Style.space(48); text: modelData.type || modelData.role; color: root.dim }
                  Label { width: Style.space(300); text: root.clip(modelData.name || modelData.role_name, 38); color: root.dim }
                  Label { width: Style.space(82); text: root.num(modelData.range_nm, 1) + " " + root.pad3(modelData.bearing) + "°"; horizontalAlignment: Text.AlignRight }
                  Label { width: Style.space(64); text: modelData.alt || ""; color: root.dim; horizontalAlignment: Text.AlignRight }
                }
                MouseArea {
                  id: rowMouse
                  anchors.fill: parent
                  hoverEnabled: true
                  cursorShape: Qt.PointingHandCursor
                  onClicked: root.selectedHex = modelData.hex
                }
              }
            }
          }

          // ---- Most notable worldwide, when nothing's close.
          Column {
            width: parent.width
            spacing: Style.space(2)
            visible: root.contacts.length === 0 && root.notableTop.length > 0

            PanelSectionHeader { text: strings.t("section.notable"); foreground: root.fg; fontFamily: root.fontFamily }
            Repeater {
              model: root.notableTop.slice(0, 4)
              Row {
                required property var modelData
                spacing: Style.space(10)
                Label { width: Style.space(16); text: modelData.symbol; color: Commons.Color.accent }
                Label { width: Style.space(120); text: modelData.ident; font.bold: true }
                Label { width: Style.space(400); text: root.clip(modelData.notable || modelData.name || modelData.role_name, 52); color: root.dim }
                Label { text: root.num(modelData.range_nm) + " NM " + root.pad3(modelData.bearing) + "°"; color: root.dim }
              }
            }
          }

          // ---- Events.
          Column {
            width: parent.width
            spacing: Style.space(2)
            visible: root.feedEvents.length > 0

            PanelSectionHeader { text: strings.t("section.events"); foreground: root.fg; fontFamily: root.fontFamily }
            Repeater {
              model: root.feedEvents.slice(0, 6)
              Row {
                required property var modelData
                spacing: Style.space(10)
                Label { width: Style.space(30); text: root.ago(modelData.t); color: root.dim; font.pixelSize: Style.font.bodySmall }
                Label {
                  width: Style.space(40)
                  text: modelData.kind
                  font.pixelSize: Style.font.bodySmall
                  font.bold: true
                  color: modelData.kind === "EMRG" || modelData.kind === "WARN" ? Commons.Color.urgent
                    : (modelData.kind === "NEAR" || modelData.kind === "RARE" || modelData.kind === "WTCH" ? Commons.Color.accent : root.dim)
                }
                Label { width: column.width - Style.space(100); text: modelData.text; font.pixelSize: Style.font.bodySmall }
              }
            }
          }
        }
      }
    }
  }
}
