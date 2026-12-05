'use strict';

// What node:net shares with node:http: the hooks by which an http.Server (a net.Server whose
// connections live in src/ops/http.rs) swaps in its own ops.
//
//   kListen(options)       -> { rid, address }; throws the op error
//   kStart()               -> starts taking connections (requests) from this[kRid]
//   kRefHandle(rid, refed)
//   kCloseHandle(rid)

module.exports = {
  kRid: Symbol('kRid'),
  kListen: Symbol('kListen'),
  kStart: Symbol('kStart'),
  kRefHandle: Symbol('kRefHandle'),
  kCloseHandle: Symbol('kCloseHandle'),
};
