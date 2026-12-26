-- Only reads. Finds pointer paths to a value of your own offline game.
-- Put in the address you found with Search by Value.
local address = 0

if address == 0 then
  uc.log("Edit the script: set the address first.")
  return
end

local task = uc.scanPointers(address, { depth = 3, maxOffset = 0x800, type = "i32" })
while not task:done() do
  uc.log("Scanning", task:progress(), "%")
  uc.sleep(1000)
end

local paths, warnings = task:wait()
for _, warning in ipairs(warnings) do
  uc.log(warning)
end
uc.log(#paths, "paths")
for i = 1, math.min(#paths, 10) do
  uc.log(paths[i], "=", paths[i]:read())
end
