(function(){
  try {
    function Blocked(){ throw new DOMException('WebRTC disabled by Aegis','NotAllowedError'); }
    window.RTCPeerConnection = Blocked;
    if (window.webkitRTCPeerConnection) window.webkitRTCPeerConnection = Blocked;
  } catch (e) {}
})();
