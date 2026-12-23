# Exercise the exact embedded template on Ruby 1.8/1.9 without RGSS or Windows.
class Win32API
  def initialize(_, name, args, result)
    @name = name
  end
  def call(*args)
    case @name
    when "socket" then 9
    when "WSAGetLastError" then 10035
    when "send"
      count = [31, args[2]].min
      $wire << args[1][0,count]
      count
    when "recv"
      return -1 if $in.empty?
      part = $in.slice!(0,23)
      args[1][0,part.size] = part
      part.size
    else 0
    end
  end
end
module Graphics
  class << self
    attr_accessor :frame_rate, :renders
  end
  self.frame_rate = ARGV[0] == "1" ? 40 : 60
  self.renders = 0
  def self.update
    self.renders += 1
    :updated
  end
end
class Scene_Title; end
module SceneManager
  def self.scene
    $scene
  end
end
class Actor
  attr_reader :level, :exp
  attr_accessor :hp, :sp, :mp, :str, :atk
  attr_writer :level, :exp if ARGV[0] == "1"
  def initialize
    @level = @exp = @hp = @sp = @mp = @str = @atk = 1
  end
  def name; "Hero"; end
  def change_level(v,show); @level = v; end
  def change_exp(v,show); @exp = v; end
  def param(i); @atk; end
  def param_rate(i); 1; end
  def param_buff_rate(i); 1; end
  def param_max(i); 999; end
  def param_min(i); 1; end
  def add_param(i,v); @atk += v; end
  def method_missing(name); 20; end
end
class Party
  attr_reader :gold
  def initialize; @gold = @count = 0; end
  def gain_gold(n); @gold += n; end
  def item_number(item)
    raise "wrong item" unless item == ($version == 1 ? 1 : $data_items[1])
    @count
  end
  def gain_item(item,n); @count += n; end
end
$version = ARGV[0].to_i
$scene = Object.new
$game_actors = Object.new
$game_actors.instance_variable_set(:@data, [nil, Actor.new])
$game_party = Party.new
$game_switches, $game_variables = [nil,false], [nil,0]
$data_items = [nil, Struct.new(:name).new("Potion")]
$data_system = Struct.new(:switches,:variables).new([nil,"Quest"],[nil,"Score"])
$wire, $in = "", ""
source = File.read("src/bridges/RpgmCheatsBridge.rb")
source.gsub!("__RGSS_VERSION__", $version.to_s)
source.gsub!("__PORT__", "18492")
source.gsub!("__SESSION__", "/test")
eval(source, TOPLEVEL_BINDING, "Main")
100.times { raise unless Graphics.update == :updated }
raise $wire unless $wire.index("/test\n") == 0 && $wire.include?('"gold":0')
$wire = ""
$in = <<EOS
{"type":"item","id":1,"value":6}
{"type":"switch","id":1,"value":true}
{"type":"actor","field":"mp","id":1,"value":11}
{"type":"actor","field":"level","id":1,"value":9}
{"type":"actor","field":"exp","id":1,"value":123}
{"type":"actor","field":"hp","id":1,"value":22}
{"type":"stat","id":1,"index":2,"value":33}
{"type":"variable","id":1,"value":{"a":[true,null,-4.5,"ok"]}}
{"type":"gold","value":750}
EOS
100.times { Graphics.update }
raise $wire if $wire.include?('"error"')
s = RpgmCheatsBridge::Json::Parser.new($wire.split("\n").last).parse["state"]
a = s["actors"]["1"]
raise $wire unless a["mp"] == 11 && a["hp"] == 22 && a["stats"][2] == 33 &&
  a["level"] == 9 && a["exp"] == 123 && s["gold"] == 750 &&
  s["items"]["1"]["value"] == 6 && s["switches"]["1"]["value"] &&
  s["variables"]["1"]["value"]["a"] == [true,nil,-4.5,"ok"]

def exchange(commands)
  $wire, $in = "", commands
  100.times { Graphics.update }
  raise $wire if $wire.include?('"error"')
end
hero = $game_actors.instance_variable_get(:@data)[1]
exchange(<<EOS)
{"op":"lock","type":"gold","value":640}
{"op":"lock","type":"actor","field":"hp","id":1,"value":64}
{"op":"lock","type":"variable","id":1,"value":-5}
EOS
50.times do
  $game_party.gain_gold(-7)
  hero.hp -= 1
  $game_variables[1] = 0
  Graphics.update
  raise "lock" unless $game_party.gold == 640 && hero.hp == 64 && $game_variables[1] == -5
end
exchange(%({"op":"unlock","type":"gold","value":640}\n))
$game_party.gain_gold(-7)
hero.hp -= 1
Graphics.update
raise "unlock" unless $game_party.gold == 633 && hero.hp == 64
base = Graphics.frame_rate
exchange(%({ "cmd": "set_speed", "speed": 0.25 }\n))
raise "slow" unless Graphics.frame_rate == 15 && $wire.include?('"speed":0.25')
exchange(%({"cmd":"set_speed","speed":1.5}\n))
raise "compound" unless Graphics.frame_rate == base * 1.5
exchange(%({"cmd":"set_speed","speed":10}\n))
raise "cap" unless Graphics.frame_rate == 240
Graphics.renders = 0
(base * 10).times { Graphics.update }
raise "logic ratio" unless Graphics.renders == 240
RpgmCheatsBridge.close
raise "restore" unless Graphics.frame_rate == base && Graphics.update == :updated
puts "Ruby #{RUBY_VERSION} RGSS#{$version}: OK"
