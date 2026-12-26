-- Only reads. Lists the program and its modules.
local process = uc.getAttachedProcess()
uc.log("Program:", process.name, "pointers of", process.pointerSize, "bytes")
for _, module in ipairs(uc.getModules()) do
  uc.log(string.format("%X  %8d KiB  %s", module.base, module.size // 1024, module.name))
end
