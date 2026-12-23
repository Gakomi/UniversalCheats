# Embedded before Main in an unpacked project. Compatible with Ruby 1.8 / 1.9.
# RGSS does not normally ship socket, json or their native extensions.
module RpgmCheatsBridge
  VERSION = __RGSS_VERSION__
  PORT = __PORT__
  TOKEN = "__SESSION__"
  PARAMS = VERSION == 1 ? [:maxhp, :maxsp, :str, :dex, :int, :pdef, :agi, :atk] :
                          [:maxhp, :maxmp, :atk, :def, :spi, nil, :agi, nil]

  # Compact UTF-8 JSON. Only parse data; never evaluate incoming Ruby.
  module Json
    def self.dump(v, parents = [])
      return "null" if parents.size > 16
      case v
      when String
        # Preserve the original bytes until Rust can validate each label.
        # Binary mode also keeps Ruby 1.9 from rejecting legacy CP932 strings.
        raw = v.dup
        raw.force_encoding("ASCII-8BIT") if raw.respond_to?(:force_encoding)
        '"' + raw.gsub(/["\\\x00-\x1f]/n) { |s| "\\u%04x" % s.unpack("C")[0] } + '"'
      when Integer, TrueClass, FalseClass
        v.to_s
      when Float
        v.finite? ? v.to_s : "null"
      when Array, Hash
        return "null" if parents.include?(v.object_id)
        path = parents + [v.object_id]
        if Array === v
          "[" + v.map { |x| dump(x, path) }.join(",") + "]"
        else
          "{" + v.map { |k,x| dump(k.to_s) + ":" + dump(x, path) }.join(",") + "}"
        end
      else
        "null"
      end
    end

    class Parser
      def initialize(text)
        @text = text
        @text.force_encoding("UTF-8") if @text.respond_to?(:force_encoding)
      end

      def token
        @text.sub!(/\A\s+/, "")
        part = @text.slice!(/\A(?:"(?:[^"\\\x00-\x1f]|\\(?:["\\\/bfnrt]|u[0-9a-fA-F]{4}))*"|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null|[\[\]{},:])/)
        raise "Invalid JSON" unless part
        part
      end

      def string(s)
        s[1...-1].gsub(/\\(?:u[0-9a-fA-F]{4}|.)/) do |esc|
          if esc[1,1] == "u"
            [esc[2,4].hex].pack("U")
          else
            {"b"=>"\b","f"=>"\f","n"=>"\n","r"=>"\r","t"=>"\t"}[esc[1,1]] || esc[1,1]
          end
        end
      end

      def value(depth = 0)
        raise "Variable nesting limit" if depth > 32
        t = token
        case t
        when "{", "["
          obj = t == "{"
          result, finish = obj ? [{}, "}"] : [[], "]"]
          if @text[0,1] == finish
            token
            return result
          end
          loop do
            if obj
              key = token
              raise "Invalid key" unless key[0,1] == '"' && token == ":"
              result[string(key)] = value(depth+1)
            else
              result << value(depth+1)
            end
            sep = token
            break if sep == finish
            raise "Invalid separator" unless sep == ","
          end
          result
        when "null" then nil
        when "true" then true
        when "false" then false
        when /\A"/ then string(t)
        when /\A-?\d/ then t =~ /[.eE]/ ? t.to_f : t.to_i
        else raise "Unexpected token"
        end
      end

      def parse
        result = value
        raise "Trailing JSON" unless @text.empty?
        result
      end
    end
  end

  class << self
    def ready?
      return false unless $game_party && $game_actors && $game_switches &&
        $game_variables && $data_system && $data_items
      scene = VERSION == 3 ? SceneManager.scene : $scene
      !scene.nil? && !scene.is_a?(Scene_Title)
    end

    def actors
      $game_actors.instance_variable_get(:@data)
    end

    def param(a, i)
      return a.param(i) if VERSION == 3
      PARAMS[i] ? a.send(PARAMS[i]) : 0
    end

    def quantity(id)
      $game_party.item_number(VERSION == 1 ? id : $data_items[id])
    end

    def named(names, values, switch)
      out = {}
      (1...names.size).each do |i|
        val = values[i]
        out[i] = {"name"=>names[i].to_s, "value"=>switch ? !!val : val}
      end
      out
    end

    def snapshot
      party, items = {}, {}
      actors.each_with_index do |a,id|
        next unless a && id > 0
        party[id] = {"name"=>a.name, "level"=>a.level, "hp"=>a.hp,
          "mp"=>(VERSION == 1 ? a.sp : a.mp), "exp"=>a.exp,
          "stats"=>(0...8).map { |i| param(a,i) }}
      end
      $data_items.each_with_index do |item,id|
        next unless item && id > 0
        items[id] = {"name"=>item.name, "value"=>quantity(id)}
      end
      {"speed"=>@speed || 1.0, "gold"=>$game_party.gold, "actors"=>party, "items"=>items,
       "switches"=>named($data_system.switches, $game_switches, true),
       "variables"=>named($data_system.variables, $game_variables, false)}
    end

    def edit_actor(a,c,v)
      raise "Unknown actor" unless a
      if c["type"] == "stat"
        i = c["index"]
        raise "Invalid stat" unless Integer === i && (0...8).include?(i)
        if VERSION == 3
          rate = a.param_rate(i) * a.param_buff_rate(i)
          raise "Zero stat rate" unless rate > 0
          target = [[v,a.param_min(i)].max,a.param_max(i)].min
          a.add_param(i, ((target-a.param(i))/rate.to_f).round)
        else
          raise "Read-only stat" unless PARAMS[i] && a.respond_to?(PARAMS[i].to_s + "=")
          a.send(PARAMS[i].to_s + "=", v)
        end
        return
      end
      case c["field"]
      when "hp" then a.hp = v
      when "mp"
        if VERSION == 1 then a.sp = v else a.mp = v end
      when "level"
        if a.respond_to?(:level=) then a.level = v else a.change_level(v,false) end
      when "exp"
        if a.respond_to?(:exp=) then a.exp = v else a.change_exp(v,false) end
      else raise "Invalid actor field"
      end
    end

    def apply(c)
      raise "No active game" unless ready?
      id, v, type = c["id"], c["value"], c["type"]
      unless type == "switch" || type == "variable"
        raise "Invalid quantity" unless Integer === v && v >= 0
      end
      if type == "gold"
        $game_party.gain_gold(v - $game_party.gold)
        return
      end
      raise "Invalid id" unless Integer === id && id > 0
      case type
      when "actor", "stat" then edit_actor(actors[id],c,v)
      when "item"
        raise "Unknown item" unless $data_items[id]
        $game_party.gain_item(VERSION == 1 ? id : $data_items[id], v - quantity(id))
      when "switch"
        raise "Invalid switch" unless id < $data_system.switches.size && (v == true || v == false)
        $game_switches[id] = v
      when "variable"
        raise "Invalid variable" unless id < $data_system.variables.size
        $game_variables[id] = v
      else raise "Invalid edit"
      end
      $game_map.need_refresh = true if $game_map
    end

    def read(c)
      id = c["id"]
      case c["type"]
      when "gold" then $game_party.gold
      when "item" then quantity(id)
      when "switch" then !!$game_switches[id]
      when "variable" then $game_variables[id]
      when "stat" then param(actors[id], c["index"])
      when "actor"
        a = actors[id]
        c["field"] == "mp" ? (VERSION == 1 ? a.sp : a.mp) : a.send(c["field"])
      end
    end

    # :held is what the game stored for the locked value, which can differ
    # when the engine clamps it. Only write when the game moves away from it.
    def hold
      return if @locks.empty? || !ready?
      @locks.each_value do |lock|
        next if lock[:failed]
        begin
          next if read(lock[:edit]) == lock[:held]
          apply(lock[:edit])
          lock[:held] = read(lock[:edit])
        rescue StandardError => e
          lock[:failed] = true
          @output << Json.dump({"type"=>"error","message"=>e.to_s}) + "\n"
        end
      end
    end

    # Returns true when an edit should be followed by a fresh snapshot.
    def command(c)
      if c["cmd"] == "set_speed"
        value = c["speed"]
        set_speed(value.to_f) if value.is_a?(Numeric) && value.to_f.finite?
        return true
      end
      unless c["op"]
        apply(c)
        return true
      end
      key = [c["type"], c["id"], c["field"], c["index"]]
      if c["op"] == "lock"
        @locks[key] = {:edit=>c, :held=>c["value"]}
      else
        @locks.delete(key)
      end
      false
    end

    # Stock RGSS runs as a 32-bit Windows process, including under Wine/Proton.
    def api(name, args)
      Win32API.new("ws2_32", name, args, "l")
    end

    def connect
      close if @started
      @locks = {}
      @close = api("closesocket","l")
      @cleanup = api("WSACleanup","")
      @send = api("send","lpll")
      @recv = api("recv","lpll")
      @error = api("WSAGetLastError","")
      return unless api("WSAStartup","lp").call(0x202, "\0"*512) == 0
      @started = true
      @sock = api("socket","lll").call(2,1,6)
      raise "socket" if failed(@sock)
      addr = [2,PORT,127,0,0,1].pack("vnC4") + "\0"*8
      raise "connect" unless api("connect","lpl").call(@sock,addr,16) == 0
      raise "nonblocking" unless api("ioctlsocket","llp").call(@sock,0x8004667e,[1].pack("V")) == 0
      @input, @output = "", TOKEN + "\n"
      @buf = "\0"*8192
      if @buf.respond_to?(:force_encoding)
        @buf.force_encoding("ASCII-8BIT")
        @input.force_encoding("ASCII-8BIT")
      end
      @next, @last = 0, nil
    rescue StandardError
      close
    end

    def failed(n)
      n == -1 || n == 0xffffffff
    end

    def set_speed(value)
      @speed = [[value, 0.25].max, 10.0].min
      @frames = 0.0
      if @speed == 1.0
        Graphics.frame_rate = @base if @base
        @base = nil
      else
        @base ||= Graphics.frame_rate
        Graphics.frame_rate = [[(@base * @speed).round, 15].max, 240].min
      end
    end

    # One call per native scene tick. Above the FPS cap, return immediately
    # for surplus ticks so the game runs Input and scene logic itself. Calling
    # scene.update here would recurse through update_basic on VX Ace.
    def renders
      return 1 unless @base
      @frames += Graphics.frame_rate / (@base * @speed)
      count = (@frames + 1e-9).floor
      @frames -= count
      count
    end

    def close
      set_speed(1.0)
      @close.call(@sock) if @sock && !failed(@sock)
      @cleanup.call if @started
      @sock, @started = nil, false
      @locks = {}
    end

    def receive
      n = @recv.call(@sock, @buf, 8192, 0)
      return if failed(n) && @error.call == 10035
      raise "closed" if failed(n) || n == 0
      @input << @buf[0,n]
      raise "oversized command" if @input.size > 1048576
      while (i = @input.index("\n"))
        line = @input.slice!(0,i+1).chomp
        fresh = true
        begin
          fresh = command(Json::Parser.new(line.strip).parse)
        rescue StandardError => e
          @output << Json.dump({"type"=>"error","message"=>e.to_s}) + "\n"
        end
        @last, @next = nil, 0 if fresh
      end
    end

    def tick
      return unless @sock
      receive
      hold
      now = Time.now.to_f
      if now >= @next && @output.empty?
        @next = now + 0.35
        begin
          packet = ready? ? {"type"=>"snapshot","state"=>snapshot} : {"type"=>"waiting"}
          line = Json.dump(packet)
        rescue StandardError => e
          line = Json.dump({"type"=>"error","message"=>e.to_s})
        end
        @output = line + "\n" if line != @last
        @last = line
      end
      return if @output.empty?
      @output.force_encoding("ASCII-8BIT") if @output.respond_to?(:force_encoding)
      n = @send.call(@sock,@output,@output.size,0)
      return if failed(n) && @error.call == 10035
      raise "closed" if failed(n) || n == 0
      @output.slice!(0,n)
    rescue StandardError
      close
    end
  end
end

class << Graphics
  unless method_defined?(:rpgmcheats_update)
    alias rpgmcheats_update update
    def update
      result = nil
      RpgmCheatsBridge.renders.times { result = rpgmcheats_update }
      RpgmCheatsBridge.tick
      result
    end
  end
end
RpgmCheatsBridge.connect
