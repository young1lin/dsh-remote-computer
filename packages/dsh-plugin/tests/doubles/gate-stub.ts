// A double of the gate library for the service tests: startGate records its options, hands
// back a handle the test can stop, and keeps the events so the test can play the Hub.
export const calls = { starts: [], events: undefined, handles: [], stops: 0, leaves: 0, leaveFails: false };

export function startGate(opts, events) {
  calls.starts.push(opts);
  calls.events = events;
  const handle = {
    state: 'connecting',
    stops: 0,
    async stop() {
      this.stops += 1;
      calls.stops += 1;
      this.state = 'stopped';
    },
    // The real library tells the Hub (machine-leave) and waits for its close; here it is a count.
    async leave() {
      calls.leaves += 1;
      if (calls.leaveFails) throw new Error('the Hub did not answer in 5 s');
      this.state = 'stopped';
    },
  };
  calls.handles.push(handle);
  return handle;
}

export function parseJoin() {
  throw new TypeError('the stub does not parse links');
}

export const loopbackAuth = {
  header(name, value) {
    const decorate = async function (headers) {
      headers[name] = value;
    };
    return { retried: false, decorate };
  },
  token() {
    const decorate = async function () {};
    return { retried: false, decorate };
  },
};
