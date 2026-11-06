# Single-thread stand-ins for the concurrency primitives Spinel rejects
# on wasm32-wasi. One request runs at a time inside one instance, so a
# lock runs its block and thread-local storage is one hash.
#
# Emitted only when ROUNDHOUSE_WASI=1. The native spinel binary keeps
# Thread, Mutex, Queue, and ConditionVariable.

class WasmLock
  def synchronize
    yield
  end

  def lock
    nil
  end

  def unlock
    nil
  end

  def try_lock
    true
  end
end

class WasmCv
  def wait(_lock)
    nil
  end

  def signal
    nil
  end

  def broadcast
    nil
  end
end

class WasmQueue
  def initialize
    @items = []
  end

  def push(item)
    @items << item
  end

  def <<(item)
    push(item)
  end

  def pop
    @items.shift
  end

  def empty?
    @items.empty?
  end

  def length
    @items.length
  end

  def size
    length
  end
end

class WasmDoneSlot
  def join(_limit = nil)
    self
  end

  def kill
    self
  end

  def alive?
    false
  end
end

module WasmSlot
  def self.bag
    @bag ||= {}
  end

  def self.lock
    WasmLock.new
  end

  def self.cv
    WasmCv.new
  end

  def self.queue
    WasmQueue.new
  end

  # Run the block on this call. There is no second thread to switch to.
  # The handle is a thread that has already finished: Timeout.timeout
  # joins its worker, and a nil handle raised NoMethodError there after
  # every block, which lobsters' Sponge then reported as a DNS failure.
  def self.spawn(*args)
    yield(*args) if block_given?
    WasmDoneSlot.new
  end
end
