from owned2 import *
import pickle
cos=code_objects(); print(len(cos))
P=pipe_table(cos)
pickle.dump(P,open('/tmp/work/dec/P.pkl','wb')); print(len(P))
