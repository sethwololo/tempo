# Sockets

The title imports 25 functions from `WS2_32`, most by ordinal. hle implements them offline
(architecture principle 6).

## WS2_32 ordinals: 57 gethostname, 111 WSAGetLastError, 115 WSAStartup

Also, for the title's other ordinal imports: 1 accept, 2 bind, 3 closesocket, 4 connect, 7
getsockopt, 8 htonl, 9 htons, 10 ioctlsocket, 13 listen, 14 ntohl, 15 ntohs, 16 recv, 17 recvfrom,
18 select, 19 send, 21 setsockopt, 23 socket, 52 gethostbyname, 116 WSACleanup.

Source: observed — the export table of the host's `C:\Windows\System32\ws2_32.dll` (Windows 11,
10.0.26300), names by ordinal.
Used by: `tempo_hle` (the table's `WS2_32` bindings).

## WSAStartup fills WSADATA and returns 0; getaddrinfo returns the error and sets it

`WSADATA` on 64-bit Windows is `{ u16 wVersion, wHighVersion; u16 iMaxSockets, iMaxUdpDg; char*
lpVendorInfo; char szDescription[257]; char szSystemStatus[129]; }`. `getaddrinfo` returns 0 or a
Windows Sockets error code, such as WSAHOST_NOT_FOUND (11001); `WSAGetLastError` gives the
thread's last error. `gethostname` fails with WSAEFAULT when the buffer is too small.

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/winsock/nf-winsock-wsastartup,
https://learn.microsoft.com/en-us/windows/win32/api/winsock/ns-winsock-wsadata,
https://learn.microsoft.com/en-us/windows/win32/api/ws2tcpip/nf-ws2tcpip-getaddrinfo,
https://learn.microsoft.com/en-us/windows/win32/api/winsock/nf-winsock-gethostname
Used by: `tempo_hle::winsock`.
